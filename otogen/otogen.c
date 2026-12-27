#include "otogen.h"
#include "otogen_resources.inc"

#include "../external/FastLZ/fastlz.h"
#include "../logging.h"
#include "../utils.h"

#include <io.h>
#include <stdio.h>
#include <string.h>

// ---------------------------------------------------------------------------
// Non-interactive options for otogen.
//
// Usage: moresampler <voicebank_dir> [options]
//   --format hiragana|romaji|english|1|2|3   input format (skips format prompt)
//   --yes, -y                 accept defaults for every prompt
//   --overwrite / --update    overwrite existing oto.ini (default) or update it
//   --vcv [1..7] / --no-vcv   generate VCV entries with the given alias option
//   --cvvc [1..4] / --no-cvvc generate CVVC entries with the given alias option
//   --vcv-alias N, --cvvc-alias N   explicit alias-list choice
//   --exclude / --no-exclude  exclude phoneme aliases when alternatives exist
//   --rename / --no-rename    rename duplicated entry names
//   --suffix TEXT             suffix inserted after all entries
//
// When any prompt-answering option is given the run is non-interactive:
// unspecified prompts fall back to their safe defaults. Answers are fed to
// the embedded Lua script through `otogen_lua_readstr`, so the Lua bytecode
// stays untouched.
// ---------------------------------------------------------------------------
typedef struct {
    int active;       // non-interactive (at least one prompt option given)
    int format;       // 0 = not given, 1 = hiragana, 2 = romaji, 3 = english
    int has_suffix;
    char suffix[256];
    int overwrite;    // 1 = overwrite / new generation, 0 = update
    int vcv_mode;     // 0 = no, 1 = yes
    int vcv_alias;    // 1..7 (0 = use default)
    int cvvc_mode;    // 0 = no, 1 = yes
    int cvvc_alias;   // 1..4 (0 = use default)
    int exclude_mode; // 0 = no, 1 = yes
    int rename_dup;   // 0 = no, 1 = yes
} otogen_opts;

static otogen_opts g_oto_opts;
static const char *g_oto_answers[32];
static char g_oto_answer_bufs[32][256];
static int g_oto_answer_n = 0;
static int g_oto_answer_i = 0;

static void oto_reset_answers(void)
{
    g_oto_answer_n = 0;
    g_oto_answer_i = 0;
}

static void oto_queue_answer(const char *s)
{
    if (g_oto_answer_n < 32) {
        int i = g_oto_answer_n++;
        snprintf(g_oto_answer_bufs[i], sizeof(g_oto_answer_bufs[i]), "%s", s);
        g_oto_answers[i] = g_oto_answer_bufs[i];
    }
}

static void oto_queue_bool(int value)
{
    oto_queue_answer(value ? "yes" : "no");
}

static int oto_parse_int_arg(const char *s, int lo, int hi, int *out)
{
    char *end = NULL;
    long v;
    if (s == NULL || *s == '\0')
        return 0;
    v = strtol(s, &end, 10);
    if (end == s || *end != '\0' || v < lo || v > hi)
        return 0;
    *out = (int)v;
    return 1;
}

static int oto_parse_options(int argc, char **argv)
{
    memset(&g_oto_opts, 0, sizeof(g_oto_opts));
    g_oto_opts.overwrite = 1;
    g_oto_opts.vcv_mode = 0;
    // CVVC (which also emits CV entries) is on by default in scripted runs so
    // that `--yes` produces a usable oto.ini instead of an empty file.
    g_oto_opts.cvvc_mode = 1;
    g_oto_opts.vcv_alias = 1;
    g_oto_opts.cvvc_alias = 1;

    for (int i = 2; i < argc; i++) {
        const char *a = argv[i];
        const char *val = NULL;
        char name[64];
        const char *eq = strchr(a, '=');
        if (strncmp(a, "--", 2) == 0 && eq != NULL) {
            size_t n = (size_t)(eq - a);
            if (n >= sizeof(name))
                n = sizeof(name) - 1;
            memcpy(name, a, n);
            name[n] = '\0';
            a = name;
            val = eq + 1;
        }
        if (strcmp(a, "--help") == 0 || strcmp(a, "-h") == 0) {
            log_tee_printf(
                "Usage: moresampler <voicebank_dir> [options]\n"
                "  --format hiragana|romaji|english|1|2|3\n"
                "  --yes, -y                 accept defaults for all prompts\n"
                "  --overwrite | --update    overwrite existing oto.ini (default) or update\n"
                "  --vcv [1..7] | --no-vcv   generate VCV entries (alias option)\n"
                "  --cvvc [1..4] | --no-cvvc generate CVVC entries (alias option)\n"
                "  --vcv-alias N | --cvvc-alias N\n"
                "  --exclude | --no-exclude  exclude phoneme aliases when alternatives exist\n"
                "  --rename | --no-rename    rename duplicated entry names\n"
                "  --suffix TEXT             suffix inserted after all entries\n");
            return -1;
        } else if (strcmp(a, "--format") == 0) {
            if (val == NULL) {
                if (i + 1 >= argc) {
                    log_tee_printf("Error: --format needs a value.\n");
                    return 0;
                }
                val = argv[++i];
            }
            if (strcmp(val, "1") == 0 || strcmp(val, "hiragana") == 0)
                g_oto_opts.format = 1;
            else if (strcmp(val, "2") == 0 || strcmp(val, "romaji") == 0)
                g_oto_opts.format = 2;
            else if (strcmp(val, "3") == 0 || strcmp(val, "english") == 0
                || strcmp(val, "arpasing") == 0)
                g_oto_opts.format = 3;
            else {
                log_tee_printf("Error: invalid format '%s'.\n", val);
                return 0;
            }
        } else if (strcmp(a, "--suffix") == 0) {
            if (val == NULL) {
                if (i + 1 >= argc) {
                    log_tee_printf("Error: --suffix needs a value.\n");
                    return 0;
                }
                val = argv[++i];
            }
            snprintf(g_oto_opts.suffix, sizeof(g_oto_opts.suffix), "%s", val);
            g_oto_opts.has_suffix = 1;
        } else if (strcmp(a, "--yes") == 0 || strcmp(a, "-y") == 0) {
            g_oto_opts.active = 1;
        } else if (strcmp(a, "--overwrite") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.overwrite = 1;
        } else if (strcmp(a, "--update") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.overwrite = 0;
        } else if (strcmp(a, "--vcv") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.vcv_mode = 1;
            if (val == NULL && i + 1 < argc && argv[i + 1][0] != '-') {
                int v;
                if (oto_parse_int_arg(argv[i + 1], 1, 7, &v)) {
                    g_oto_opts.vcv_alias = v;
                    i++;
                }
            } else if (val != NULL) {
                int v;
                if (!oto_parse_int_arg(val, 1, 7, &v)) {
                    log_tee_printf("Error: invalid VCV alias option '%s'.\n", val);
                    return 0;
                }
                g_oto_opts.vcv_alias = v;
            }
        } else if (strcmp(a, "--vcv-alias") == 0) {
            if (val == NULL) {
                if (i + 1 >= argc) {
                    log_tee_printf("Error: --vcv-alias needs a value.\n");
                    return 0;
                }
                val = argv[++i];
            }
            if (!oto_parse_int_arg(val, 1, 7, &g_oto_opts.vcv_alias)) {
                log_tee_printf("Error: invalid VCV alias option '%s'.\n", val);
                return 0;
            }
            g_oto_opts.active = 1;
            g_oto_opts.vcv_mode = 1;
        } else if (strcmp(a, "--no-vcv") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.vcv_mode = 0;
        } else if (strcmp(a, "--cvvc") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.cvvc_mode = 1;
            if (val == NULL && i + 1 < argc && argv[i + 1][0] != '-') {
                int v;
                if (oto_parse_int_arg(argv[i + 1], 1, 4, &v)) {
                    g_oto_opts.cvvc_alias = v;
                    i++;
                }
            } else if (val != NULL) {
                int v;
                if (!oto_parse_int_arg(val, 1, 4, &v)) {
                    log_tee_printf("Error: invalid CVVC alias option '%s'.\n", val);
                    return 0;
                }
                g_oto_opts.cvvc_alias = v;
            }
        } else if (strcmp(a, "--cvvc-alias") == 0) {
            if (val == NULL) {
                if (i + 1 >= argc) {
                    log_tee_printf("Error: --cvvc-alias needs a value.\n");
                    return 0;
                }
                val = argv[++i];
            }
            if (!oto_parse_int_arg(val, 1, 4, &g_oto_opts.cvvc_alias)) {
                log_tee_printf("Error: invalid CVVC alias option '%s'.\n", val);
                return 0;
            }
            g_oto_opts.active = 1;
            g_oto_opts.cvvc_mode = 1;
        } else if (strcmp(a, "--no-cvvc") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.cvvc_mode = 0;
        } else if (strcmp(a, "--exclude") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.exclude_mode = 1;
        } else if (strcmp(a, "--no-exclude") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.exclude_mode = 0;
        } else if (strcmp(a, "--rename") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.rename_dup = 1;
        } else if (strcmp(a, "--no-rename") == 0) {
            g_oto_opts.active = 1;
            g_oto_opts.rename_dup = 0;
        } else {
            log_tee_printf("Error: unknown otogen option '%s'. Use --help for usage.\n", argv[i]);
            return 0;
        }
    }
    return 1;
}

/// Build the Lua prompt answers in the exact order that `lconfig` asks them.
/// `has_existing_oto` mirrors `config.in_oto ~= nil` in the script.
static void oto_build_answers(int has_existing_oto)
{
    oto_reset_answers();
    int fmt = g_oto_opts.format ? g_oto_opts.format : 2;
    if (has_existing_oto)
        oto_queue_bool(g_oto_opts.overwrite);
    if (fmt == 1 || fmt == 2) {
        // Japanese: VCV? CVVC? then the VCV alias list and the CVVC alias
        // list (plus exclude?) as each generator is configured. Note that the
        // compiled Lua bytecode asks both yes/no questions before the alias
        // lists, which is the order mirrored here.
        char b[16];
        oto_queue_bool(g_oto_opts.vcv_mode);
        oto_queue_bool(g_oto_opts.cvvc_mode);
        if (g_oto_opts.vcv_mode) {
            int v = g_oto_opts.vcv_alias;
            if (v < 1 || v > 7)
                v = 1;
            snprintf(b, sizeof(b), "%d", v);
            oto_queue_answer(b);
        }
        if (g_oto_opts.cvvc_mode) {
            int v = g_oto_opts.cvvc_alias;
            if (v < 1 || v > 4)
                v = 1;
            snprintf(b, sizeof(b), "%d", v);
            oto_queue_answer(b);
            if (v == 2 || v == 4)
                oto_queue_bool(g_oto_opts.exclude_mode);
        }
    }
    // Both Japanese (new/overwrite mode) and English end with the rename prompt.
    // In update mode the script skips it; an unused queued answer is harmless.
    oto_queue_bool(g_oto_opts.rename_dup);
}

static int oto_read_stdin_line(char *buf, size_t n)
{
    memset(buf, 0, n);
    if (fgets(buf, (int)n, stdin) == NULL) {
        buf[0] = '\0';
        return 0;
    }
    return 1;
}

static const luaL_Reg otogen_ext_regs[] = {
    {"is_consonant", otogen_lua_is_consonant},
    {"printstr", otogen_lua_printstr},
    {"readstr", otogen_lua_readstr},
    {NULL, NULL}
};

static inline wchar_t *utf8_to_wchar(const char *s)
{
    int n;
    wchar_t *d;

    if (s == NULL)
        return NULL;
    n = MultiByteToWideChar(65001, 0, s, -1, NULL, 0);
    d = (wchar_t *)calloc((size_t)n, sizeof(wchar_t));
    MultiByteToWideChar(65001, 0, s, -1, d, n);
    return d;
}

static inline char *wchar_to_utf8(const wchar_t *s)
{
    int n;
    char *d;

    if (s == NULL)
        return NULL;
    n = WideCharToMultiByte(65001, 0, s, -1, NULL, 0, NULL, NULL);
    d = (char *)malloc((size_t)n);
    WideCharToMultiByte(65001, 0, s, -1, d, n, NULL, NULL);
    return d;
}

int otogen_lua_printstr(lua_State *L)
{
    const char *s = lua_tolstring(L, 1, NULL);
    wchar_t *w = utf8_to_wchar(s);
    char *mbs = wchar_to_mbs(w);
    log_tee_printf("%s", mbs);
    free(mbs);
    free(w);
    lua_settop(L, -2);
    return 1;
}


int otogen_lua_readstr(lua_State *L)
{
    char buf[256];
    memset(buf, 0, 256);
    if (g_oto_opts.active) {
        if (g_oto_answer_i < g_oto_answer_n) {
            snprintf(buf, sizeof(buf), "%s", g_oto_answers[g_oto_answer_i]);
            if (getenv("OTOGEN_DEBUG") != NULL)
                fprintf(stderr, "otogen: answer %d/%d = '%s'\n",
                    g_oto_answer_i + 1, g_oto_answer_n, buf);
            g_oto_answer_i++;
        } else {
            log_tee_printf("\nError: no scripted answer left for prompt.\n");
            exit(1);
        }
    } else if (fgets(buf, 256, stdin) == NULL) {
        // Without this guard the Lua prompt loops forever on EOF (e.g. when
        // stdin is redirected or closed early), flooding stdout endlessly.
        log_tee_printf("\nError: unexpected end of input.\n");
        exit(1);
    }
    for (int i = 255; i > 0; i--) {
        if (buf[i] == '\r' || buf[i] == '\n' || buf[i] == '\0')
            buf[i] = '\0';
        else
            break;
    }
    wchar_t *w = mbs_to_wchar(buf);
    char *utf8 = wchar_to_utf8(w);
    lua_pushstring(L, utf8);
    free(utf8);
    free(w);
    return 1;
}

int otogen_lua_is_consonant(lua_State *L)
{
    otogen_ctx *ctx = *(otogen_ctx **)lua_touserdata(L, 1);
    const char *ph = lua_tolstring(L, 2, NULL);
    wchar_t *w = utf8_to_wchar(ph);
    int yes = otogen_is_consonant(ctx->phdict, w);
    free(w);
    lua_settop(L, -3);
    lua_pushboolean(L, yes);
    return 1;
}

static wchar_t *otogen_fastlz_to_wchar(const void *src, size_t clen, int dlen)
{
    size_t cap = (size_t)dlen + 512;
    void *buf = calloc(cap, 1);
    memcpy(buf, src, clen);
    size_t n = clen;
    int pass = 2;
    do {
        void *tmp = malloc(cap);
        n = (size_t)fastlz_decompress(buf, (int)n, tmp, (int)cap);
        memcpy(buf, tmp, n);
        free(tmp);
        pass--;
    } while (pass > 0);
    if (strlen((const char *)buf) != n)
        ((char *)buf)[n] = 0;
    int count = MultiByteToWideChar(65001, 0, (LPCCH)buf, -1, NULL, 0);
    wchar_t *wide = (wchar_t *)calloc((size_t)count, sizeof(wchar_t));
    MultiByteToWideChar(65001, 0, (LPCCH)buf, -1, wide, count);
    free(buf);
    return wide;
}

const char *otogen_luac_reader(lua_State *L, void *ud, size_t *sz)
{
    (void)L;
    (void)ud;
    static int fed;
    if (fed)
        return NULL;
    fed = 1;
#if MORESAMPLER_ARCH == 64
    *sz = otogen_luac64_size;
    return (const char *)otogen_luac64;
#else
    *sz = otogen_luac_size;
    return (const char *)otogen_luac;
#endif
}

static void push_label_table(lua_State *L, otogen_ctx *ctx, int fi)
{
    otogen_label *lab = ctx->labels[fi];
    wchar_t *base = path_basename(ctx->wav_paths[fi]);

    lua_createtable(L, 0, 0);
    if (lab != NULL) {
        for (int k = 0; k < lab->nseg; k++) {
            lua_createtable(L, 0, 0);
            lua_pushnumber(L, lab->tbegin[k]);
            lua_setfield(L, -2, "tbegin");
            lua_pushnumber(L, lab->tend[k]);
            lua_setfield(L, -2, "tend");
            char *ph = wchar_to_utf8(lab->phoneme[k]);
            lua_pushstring(L, ph ? ph : "");
            free(ph);
            lua_setfield(L, -2, "phoneme");
            if (lab->grapheme[k] != NULL) {
                char *gr = wchar_to_utf8(lab->grapheme[k]);
                lua_pushstring(L, gr);
                free(gr);
            } else {
                lua_pushnil(L);
            }
            lua_setfield(L, -2, "grapheme");
            lua_rawseti(L, -2, k + 1);
        }
    }
    char *name = wchar_to_utf8(base);
    lua_pushstring(L, name ? name : "");
    lua_setfield(L, -2, "name");
    free(name);
    free(base);
}

static void load_index_csv(otogen_ctx *ctx, const wchar_t *dir, const wchar_t *text)
{
    wchar_t *pref = path_dir_prefix(dir);
    int nline = count_lines(text);
    int n = 0;
    signed int len = (signed int)wcslen(text);
    signed int i = 0;

    ctx->wav_paths = (wchar_t **)calloc((size_t)nline, sizeof(wchar_t *));
    ctx->aliases = (wchar_t **)calloc((size_t)nline, sizeof(wchar_t *));
    while (i < len) {
        signed int start = i;
        signed int end;
        wchar_t *line;
        size_t comma = 0;

        if (text[i] == 13 || text[i] == 10)
            break;
        end = i;
        while (end < len && text[end] != 10 && text[end] != 13)
            end++;
        line = wstr_ndup(&text[start], (size_t)(end - start));
        while (comma < (size_t)(end - start) && line[comma] != L',')
            comma++;
        if (comma >= (size_t)(end - start)) {
            free(line);
            break;
        }
        {
            wchar_t *fn = wstr_ndup(line, comma);
            ctx->wav_paths[n] = wstr_concat(pref, fn);
            ctx->aliases[n] = wstr_dup(line + comma + 1);
            free(fn);
            n++;
        }
        free(line);
        i = end;
        while (i < len && (text[i] == 10 || text[i] == 13))
            i++;
        if (i >= len)
            break;
    }
    ctx->nfile = n;
    free(pref);
}

static int greedy_unmatched(otogen_g2p *g, const wchar_t *alias)
{
    signed int n = (signed int)wcslen(alias);
    int pos = 0;

    while (pos < n) {
        int take = (int)g->max_glen;
        int found = 0;
        if (n - pos < take)
            take = n - pos;
        while (take > 0) {
            wchar_t *s = wstr_ndup(&alias[pos], (size_t)take);
            otogen_hnode *h = otogen_hash_find(g->map, s);
            free(s);
            if (h != NULL) {
                pos += (int)wcslen(h->key);
                found = 1;
                break;
            }
            take--;
        }
        if (!found)
            return 1;
    }
    return 0;
}

static inline void pool_vowel_gmms(otogen_ctx *ctx)
{
    lrh_model *model = ctx->model;
    int nstream = model->nstream;
    int nstate = ctx->nstate;
    int ngmm;
    lrh_gmm_stat **gmm_stats;
    lrh_duration_stat **dur_stats;

    ngmm = model->streams[0]->ngmm;
    gmm_stats = (lrh_gmm_stat **)malloc((size_t)nstream * sizeof(lrh_gmm_stat *));
    dur_stats = (lrh_duration_stat **)malloc((size_t)nstate * sizeof(lrh_duration_stat *));
    for (int s = 0; s < nstream; s++)
        gmm_stats[s] = lrh_gmm_stat_from_gmm(model->streams[s]->gmms[0]);
    for (int i = 0; i < nstate; i++)
        dur_stats[i] = lrh_duration_stat_from_duration(model->durations[0]);

    if (ngmm > 0) {
        for (int s = 0; s < nstream; s++) {
            lrh_stream *stm = model->streams[s];
            for (int i = 0; i < ngmm; i++) {
                int ph = i / nstate;
                int stt = i % nstate;
                wchar_t *name = ctx->phdict->names[ph];
                lrh_duration_stat *ds;
                lrh_gmm_stat *gs;
                lrh_gmm *gmm;
                int ndim;

                if (otogen_is_silence(ctx->phdict, name)
                    || otogen_is_consonant(ctx->phdict, name))
                    continue;
                ds = dur_stats[stt];
                ds->ocpsum += 1.0f;
                ds->valsum += model->durations[i]->mean;
                ds->sqrsum += model->durations[i]->var;
                gs = gmm_stats[s];
                gs->ocpsum += 1.0f;
                gs->weightsum[0] += 1.0f;
                ndim = gs->ndim;
                if (ndim <= 0)
                    continue;
                gmm = stm->gmms[i];
                for (int k = 0; k < ndim; k++) {
                    gs->valsum[k] += gmm->mean[k];
                    gs->sqrsum[k] += gmm->var[k];
                }
            }
        }
    }

    for (int s = 0; s < nstream; s++) {
        lrh_gmm_stat *gs = gmm_stats[s];
        int ndim = gs->ndim;
        if (ndim <= 0)
            continue;
        for (int k = 0; k < ndim; k++) {
            gs->valsum[k] /= gs->ocpsum;
            gs->sqrsum[k] /= gs->ocpsum;
        }
    }
    for (int i = 0; i < nstate; i++) {
        lrh_duration_stat *ds = dur_stats[i];
        ds->valsum /= ds->ocpsum;
        ds->sqrsum = 1.0f;
    }

    if (ngmm > 0) {
        for (int s = 0; s < nstream; s++) {
            lrh_stream *stm = model->streams[s];
            lrh_gmm_stat *gs = gmm_stats[s];
            int ndim = gs->ndim;
            for (int i = 0; i < ngmm; i++) {
                int ph = i / nstate;
                wchar_t *name = ctx->phdict->names[ph];
                lrh_gmm *gmm;

                if (otogen_is_silence(ctx->phdict, name)
                    || otogen_is_consonant(ctx->phdict, name))
                    continue;
                if (ndim <= 0)
                    continue;
                gmm = stm->gmms[i];
                for (int k = 0; k < ndim; k++) {
                    gmm->mean[k] = gs->valsum[k];
                    gmm->var[k] = gs->sqrsum[k];
                }
            }
        }
    }

    for (int s = 0; s < model->nstream; s++)
        lrh_delete_gmm_stat(gmm_stats[s]);
    for (int i = 0; i < nstate; i++)
        lrh_delete_duration_stat(dur_stats[i]);
    free(gmm_stats);
    free(dur_stats);
}

int main_oto_generation(int argc, char **argv)
{
    int rc = 1;
    otogen_ctx *ctx = NULL;
    wchar_t *hiragana = NULL, *romaji = NULL, *english = NULL;
    wchar_t *src_dir = NULL;
    wchar_t *oto_path = NULL;
    lua_State *L = NULL;
    {
        int ok = oto_parse_options(argc, argv);
        if (ok == 0)
            return 1;
        if (ok < 0)
            return 0;
    }
    L = luaL_newstate();
    luaL_openlibs(L);
    luaL_checkversion(L);
    lua_createtable(L, 0, 3);
    luaL_setfuncs(L, otogen_ext_regs, 0);
    lua_setglobal(L, "ext");

    int err = lua_load(L, otogen_luac_reader, NULL, "lmain", "binary");
    if (err != 0)
        goto interp_fail;
    err = lua_pcall(L, 0, 0, 0);
    if (err != 0) {
        lua_settop(L, -2);
        goto interp_fail;
    }

    log_tee_printf("=== Moresampler oto.ini Generation Mode ===\n");
    src_dir = mbs_to_wchar(argv[1]);
    {
        wchar_t *pref = path_dir_prefix(src_dir);
        oto_path = wstr_concat(pref, L"oto.ini");
        free(pref);
    }

    hiragana = otogen_fastlz_to_wchar(g2p_hiragana_flz, g2p_hiragana_flz_size, g2p_hiragana_dlen);
    romaji = otogen_fastlz_to_wchar(g2p_romaji_flz, g2p_romaji_flz_size, g2p_romaji_dlen);
    english = otogen_fastlz_to_wchar(g2p_english_flz, g2p_english_flz_size, g2p_english_dlen);
    ctx = otogen_ctx_create();

    char buf[256];
    memset(buf, 0, sizeof(buf));
    int fmt_choice = g_oto_opts.format;
    if (fmt_choice == 0 && g_oto_opts.active) {
        // Non-interactive runs default to romaji unless --format is given.
        fmt_choice = 2;
    }
    if (fmt_choice == 0) {
        log_tee_printf("1) Japanese (hiragana/katakana)\n2) Japanese (romaji)\n3) English (arpasing)\n");
        log_tee_printf("Please select the input format: ");
        oto_read_stdin_line(buf, sizeof(buf));
        if (buf[0] == '1')
            fmt_choice = 1;
        else if (buf[0] == '2')
            fmt_choice = 2;
        else
            fmt_choice = 3;
    } else {
        log_tee_printf("Input format: %s (from command line)\n",
            fmt_choice == 1 ? "1) Japanese (hiragana/katakana)"
            : fmt_choice == 2 ? "2) Japanese (romaji)" : "3) English (arpasing)");
    }
    const char *lang;
    const char *variant;
    if (fmt_choice == 1) {
        ctx->g2p = otogen_g2p_from_csv(hiragana);
        otogen_load_phdict(ctx, k_phoneme_jp_json);
        variant = "hiragana";
        lang = "japanese";
    } else if (fmt_choice == 2) {
        ctx->g2p = otogen_g2p_from_csv(romaji);
        otogen_load_phdict(ctx, k_phoneme_jp_json);
        variant = "romaji";
        lang = "japanese";
    } else {
        ctx->g2p = otogen_g2p_from_csv(english);
        otogen_load_phdict(ctx, k_phoneme_en_json);
        ctx->refine_sec = 0.07f;
        variant = "arpasing";
        lang = "english";
    }
    log_tee_printf("Dictionary loaded. Language: %s, variant: %s\n", lang, variant);

    lua_getglobal(L, "config");
    lua_createtable(L, 0, 0);
    lua_pushstring(L, lang);
    lua_setfield(L, -2, "language");
    lua_pushstring(L, variant);
    lua_setfield(L, -2, "variant");
    lua_setfield(L, -2, "format");

    wchar_t *idx_dir = path_dir_prefix(src_dir);
    wchar_t *idx_path = wstr_concat(idx_dir, L"index.csv");
    wchar_t *idx_text = read_file_acp(idx_path);
    free(idx_path);
    free(idx_dir);
    if (idx_text == NULL) {
        if (otogen_scan_wavs(ctx, src_dir) == 0) {
            log_tee_printf("Error: can't access directory.\n");
            goto wait_fail;
        }
        log_tee_printf("%d .wav files detected.\n", ctx->nfile);
        if (ctx->nfile <= 14) {
            log_tee_printf("Insufficient data to initialize training. At least 15 .wav files are required.\n");
            goto wait_fail;
        }
        if (otogen_aliases_from_wavs(ctx) == 0)
            goto wait_fail;
    } else {
        load_index_csv(ctx, src_dir, idx_text);
        free(idx_text);
    }

    {
        int has_existing_oto = 0;
        wchar_t *oto_w = read_file_acp(oto_path);
        if (oto_w != NULL) {
            has_existing_oto = 1;
            char *utf8 = wchar_to_utf8(oto_w);
            lua_getglobal(L, "config");
            lua_pushstring(L, utf8);
            lua_setfield(L, -2, "in_oto");
            lua_settop(L, -2);
            free(utf8);
            free(oto_w);
        }
        if (g_oto_opts.active)
            oto_build_answers(has_existing_oto);
    }
    lua_getglobal(L, "lconfig");
    err = lua_pcall(L, 0, 0, 0);
    if (err != 0) {
        lua_settop(L, -2);
        log_tee_printf("Error: failed to configure oto generation (error code = %d).\n", err);
        goto bug_fail;
    }

    if (g_oto_opts.has_suffix) {
        snprintf(buf, sizeof(buf), "%s\n", g_oto_opts.suffix);
        log_tee_printf("Suffix: %s\n", g_oto_opts.suffix);
    } else if (g_oto_opts.active) {
        buf[0] = '\0';
    } else {
        log_tee_printf("Enter a suffix to be inserted after all entries (or leave it blank): ");
        oto_read_stdin_line(buf, 256);
    }
    {
        wchar_t *suf = mbs_to_wchar(buf);
        signed int sl = (signed int)wcslen(suf);
        if (sl > 0) {
            suf[sl - 1] = 0;
            if (sl != 1) {
                char *utf8 = wchar_to_utf8(suf);
                lua_getglobal(L, "config");
                lua_pushstring(L, utf8);
                lua_setfield(L, -2, "suffix");
                lua_settop(L, -2);
                free(utf8);
                for (int i = 0; i < ctx->nfile; i++) {
                    const wchar_t *al = ctx->aliases[i];
                    signed int aln = (signed int)wcslen(al);
                    if (sl - 1 < aln && wcscmp(&al[aln - (sl - 1)], suf) == 0)
                        ctx->aliases[i][aln - (sl - 1)] = 0;
                }
            }
        }
        free(suf);
    }

    log_tee_printf("Listing files containing unidentified characters:\n");
    {
        int bad = 0;
        for (int i = 0; i < ctx->nfile; i++) {
            wchar_t *base = path_basename(ctx->wav_paths[i]);
            if (greedy_unmatched(ctx->g2p, ctx->aliases[i])) {
                char *m = wchar_to_mbs(base);
                log_tee_printf("%s\n", m);
                free(m);
                bad++;
            }
            free(base);
        }
        log_tee_printf("(%d files in total)\n", bad);
        if (bad != 0)
            log_tee_printf("Removing these files may improve estimation accuracy.\n");
    }

    log_tee_printf("Loading and analyzing audio...\n");
    if (otogen_analyze_audio(ctx) == 0)
        goto wait_fail;
    if (ctx->observset == NULL)
        goto wait_fail;

    log_tee_printf("Initializing segmentation...\n");
    otogen_init_segmentation(ctx);
    if (ctx->segset == NULL)
        goto wait_fail;

    log_tee_printf("Initializing model...\n");
    otogen_init_model(ctx, 0);
    otogen_load_boundary_model(ctx);
    if (ctx->model == NULL)
        goto wait_fail;

    lrh_duration_vfloor = 30.0f;
    lrh_output_vfloor = 0.5f;
    ctx->model->streams[1]->weight = 0.5f;

    log_tee_printf("Training (1st stage)...\n");
    {
        int it = 0;
        FP_TYPE prev = 0.0f;

        for (;;) {
            ++it;
            printf("Iteration %d/%d: ", it, 5);
            fflush(stdout);
            lrh_model_stat *st = lrh_model_stat_from_model(ctx->model);
            FP_TYPE sum = 0.0f;
            if (ctx->nfile > 0) {
                for (int fi = 0; fi < ctx->nfile; fi++) {
                    lrh_observ *ob = ctx->observset->samples[fi];
                    lrh_seg *seg = ctx->segset->samples[fi];

                    seg->time[seg->nseg - 1] = ob->nt;
                    lrh_inference_duration_extra = ctx->duration_extra[fi];
                    FP_TYPE ll = lrh_estimate_geometric(st, ctx->model, ob, seg);
                    if (ll < -1000000000.0)
                        fprintf(stderr,
                            "Warning: unsuccessful inference on sample %d/%d.\n",
                            fi + 1, ctx->nfile);
                    sum += ll;
                }
            }
            FP_TYPE mean = sum / (FP_TYPE)ctx->nfile;
            printf("Mean log likelihood = %f\n", (double)mean);
            lrh_model_update(ctx->model, st, 1);
            pool_vowel_gmms(ctx);
            lrh_delete_model_stat(st);
            if ((unsigned)(it - 1) > 1 && prev + 1.0 >= (double)mean) {
                printf("Convergence reached at iteration %d.\n", it);
                break;
            }
            prev = mean;
            if (it == 5)
                break;
        }
    }

    log_tee_printf("Training (2st stage)...\n");
    otogen_train(ctx, 7, 1);

    log_tee_printf("Editing model...\n");
    otogen_limit_consonant_durations(ctx);

    lrh_duration_vfloor = 1.0f;
    lrh_output_vfloor = 0.01f;
    puts("Training (3rd stage)...");
    otogen_train(ctx, 6, 1);
    puts("Aligning...");
    otogen_align(ctx, 0);
    puts("Refining alignment...");
    otogen_refine_alignment(ctx, 1);
    otogen_fill_label_times(ctx);

    log_tee_printf("Generating oto.ini...\n");
    lua_getglobal(L, "lmain");
    lua_createtable(L, 0, 0);
    lua_createtable(L, 0, 0);
    lua_pushstring(L, lang);
    lua_setfield(L, -2, "language");
    lua_pushstring(L, variant);
    lua_setfield(L, -2, "variant");
    lua_setfield(L, -2, "format");
    lua_createtable(L, 0, 0);
    for (int i = 0; i < ctx->nfile; i++) {
        push_label_table(L, ctx, i);
        lua_rawseti(L, -2, i + 1);
    }
    lua_setfield(L, -2, "label_list");
    {
        otogen_ctx **box = (otogen_ctx **)lua_newuserdata(L, sizeof(otogen_ctx *));
        *box = ctx;
    }
    lua_setfield(L, -2, "ptr");
    err = lua_pcall(L, 1, 1, 0);
    if (err != 0) {
        lua_settop(L, -2);
        log_tee_printf("Error: failed to generate oto (error code = %d).\n", err);
        goto bug_fail;
    }

    const char *result = lua_tolstring(L, -1, NULL);
    wchar_t *result_w = utf8_to_wchar(result);
    // Keep a backup of any existing oto.ini before overwriting it, so a bad
    // run can always be undone.
    {
        wchar_t *bak_path = wstr_concat(oto_path, L".bak");
        if (GetFileAttributesW(oto_path) != INVALID_FILE_ATTRIBUTES) {
            if (CopyFileW(oto_path, bak_path, FALSE)) {
                char *bak_mbs = wchar_to_mbs(bak_path);
                log_tee_printf("Backed up existing oto.ini to %s\n", bak_mbs);
                free(bak_mbs);
            }
        }
        free(bak_path);
    }
    FILE *out = _wfopen(oto_path, L"w");
    if (out == NULL) {
        free(result_w);
        log_tee_printf("Error: can't write oto.ini.\n");
        goto wait_fail;
    }
    log_tee_printf("Saving...\n");
    char *result_mbs = wchar_to_mbs(result_w);
    fputs(result_mbs, out);
    fclose(out);
    free(result_mbs);
    free(result_w);
    // Only wait for a key press in an interactive console; automated / host
    // driven invocations (including scripted runs) must not hang here.
    if (!g_oto_opts.active && _isatty(_fileno(stdin)))
        system("pause");
    rc = 0;
    goto cleanup;

interp_fail:
    log_tee_printf("Error: failed to initialize interpreter (error code = %d).\n", err);
bug_fail:
    log_tee_printf("It's likely that you ran into a bug. Please send a bug report to the author <k.hua.kanru [at] ieee.org>\n");
    log_tee_printf("Oto generation terminated.\n");
    goto cleanup;
wait_fail:
    if (!g_oto_opts.active && _isatty(_fileno(stdin)))
        getchar();
cleanup:
    oto_reset_answers();
    free(src_dir);
    free(oto_path);
    if (ctx != NULL)
        otogen_ctx_free(ctx);
    free(hiragana);
    free(romaji);
    free(english);
    lua_close(L);
    return rc;
}

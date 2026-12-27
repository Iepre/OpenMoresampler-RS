# C core changes (fixed build of the original OpenMoresampler C code)

The 64-bit binary `build64/moresampler.exe` (installed as `moresampler-c.exe`)
is compiled from the original C source in this repository with the small fixes
listed below. The DSP, LLSM synthesis, and otogen algorithms are unchanged;
for actual resampler calls the output matches the original 32-bit
`moresampler.exe` (same length, maximum sample difference about 0.00018).

## `main.c`

1. `detect_mode`: added an `argc < 5` check returning `MODE_USAGE`. The
   original read `argv[4]` and `argv[3]` when `argc` was only 3-4, causing an
   out-of-bounds read / `strlen(NULL)` crash.
2. `detect_mode`: when `argv[1]` is an existing directory, return
   `MODE_OTO_GENERATION` even if extra arguments are present (for example
   `moresampler <voicebank> --format romaji --yes`). The original only treated
   the call as otogen when `argc >= 3` and `argv[2]` was not an option, so it
   was impossible to pass automation options to otogen.
3. `MODE_USAGE` branch: return exit code 1 (instead of 0) and only call
   `getchar()` when stdin is a console (`_isatty`), avoiding hangs when run
   automatically or with redirected stdin. Added `<io.h>` and `<stdio.h>`.

## `resampler.c`

4. `main_resampler`: check for `parse_resampler_args` returning `NULL` (when
   argc <= 4) and print an error with exit code 1. The original dereferenced
   `NULL` (`args->pitch`).

## `llsmsynth.c`

5. `main_llsmsynth`: check for `xchg_import` returning `NULL`, a missing
   `"data"` node, or `lmix_from_xchg` returning `NULL`, then print an error and
   return 1. The original called `xchg_node_get_field(NULL, ...)` and crashed
   when the pack file did not exist or was malformed. Added `<logging.h>` for
   `log_tee_printf`.

## `wavtool.c`

6. `main_wavtool`: check for `parse_wavtool_args` returning `NULL`, report an
   error, and return 1.
7. `main_wavtool`: replaced `wcscmp(in_name + 2, out_name)` with the safe check
   `in_name_len > 2 && wcscmp(in_name + 2, out_name) == 0`; names shorter than
   2 characters previously read past the string.
8. `wavtool_append_index`: check `_wfopen(..., L"rb+")` returning `NULL` and
   return -1 instead of calling `xchg_file_lock(NULL)`; `main_wavtool` checks
   the result and exits with code 1 and a message. Also check `_wfopen(..., L"w")`
   when creating the index file.
9. `main_wavtool` (mode 5): when the index file cannot be read or `nnotes <= 0`,
   report an error, free memory, and return 1. The original accessed `notes[-1]`
   with `nnotes == 0` inside `wavtool_process_segment` and crashed.

## `otogen/otogen.c`

10. `otogen_lua_readstr`: when `fgets` hits EOF, print an error and `exit(1)`.
    The original returned an empty string, causing the `ext.readyn` /
    `ext.listopt` loops in the Lua script to loop forever and print tens of
    megabytes of `"Please enter \"yes\" or \"no\"."` to stdout when stdin was
    closed early. Added `<io.h>` and `<stdio.h>`.
11. `main_oto_generation`: the `system("pause")` after saving `oto.ini` and the
    `getchar()` in `wait_fail` only run when stdin is a console (`_isatty`),
    avoiding hangs when called by a host or script.
12. **Non-interactive command-line mode** (for automation / batch OpenUtau
    jobs): `main_oto_generation` parses `argv[2..]`:
    `--format hiragana|romaji|english|1|2|3`, `--yes`/`-y`,
    `--overwrite`/`--update`, `--vcv [1..7]`/`--no-vcv`, `--cvvc [1..4]`/
    `--no-cvvc`, `--vcv-alias N`, `--cvvc-alias N`, `--exclude`/`--no-exclude`,
    `--rename`/`--no-rename`, `--suffix TEXT`, `--help`/`-h` (including the
    `--opt=value` form). Answers are preloaded into `g_oto_answers`, and the
    Lua stdin reader (`otogen_lua_readstr`) takes them from this queue instead
    of reading the keyboard; if the queue is exhausted it falls back to real
    stdin (`oto_read_stdin_line`, EOF -> exit 1). When any otogen option is
    present, every prompt receives a chosen or safe default answer (romaji
    format, overwrite, CVVC enabled with alias 1, no VCV, no exclude/rename,
    empty suffix), so the run never blocks waiting for input. `--update`
    answers "no" to the overwrite prompt so Lua runs its update path instead
    of generating from scratch. Invalid options print an error and return 1.
13. `main_oto_generation`: when `oto.ini` already exists, the old file is
    backed up as `oto.ini.bak` with `CopyFileW` before it is overwritten
    (including in `--update` mode).

## Build notes

- Toolchain: portable w64devkit (GCC 16.2.0, MinGW-w64), CMake 4.5.1.
- Configuration: `cmake -S . -B build64 -G "MinGW Makefiles" -DMORESAMPLER_ARCH=64 -DCMAKE_BUILD_TYPE=Release`
- Output: `build64/moresampler.exe` (64-bit, ~1.2 MB), installed as
  `moresampler-c.exe` next to `moresampler-rs.exe` and in a standalone
  `MoresamplerC` folder.
- Harmless compiler warnings (the `min`/`max` macros colliding with
  `windows.h`, `_wfopen` redeclaration in `mrq.c`, etc.) were left untouched.

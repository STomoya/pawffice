# pawffice

pawffice is a pure Rust library, with a Python binding, that reads Office files and extracts their content as a graph: shapes become nodes, and arrows become edges. Japanese business documents are the main target.

It extracts and never renders. It never calls a network service or an LLM.

## Hard rules

- **No unsafe code.** `unsafe_code = "forbid"` applies to every crate, including the Python binding. Never add an exception.
- **No C in the build.** Do not add a dependency that compiles or links bundled C code. Fuzzing is the only exception.
- **Permissive licenses only.** The project is Apache-2.0, and `just deny` checks every dependency.
- **Every input file is hostile.** No file may cause a panic, a stack overflow, an endless loop or unbounded memory use. Outside tests, do not use `unwrap`, `expect`, `panic!` or slice indexing.
- **Return what can be read.** Fail only when there is no usable document. Otherwise return a partial graph with warnings.
- **Guesses are marked.** Never present a connection inferred from position as one stored in the file.
- **Output is deterministic.** The same file and version give byte-identical JSON on every platform. Never iterate a `HashMap` into output.

## Architecture

- `crates/pawffice_core`: everything the formats share, such as safe ZIP access, drawing parsing, arrow matching, the graph types and the output.
- `crates/pawffice_<format>`: one reader crate per Office format, such as `pawffice_pptx`. It resolves shape positions before passing them to core.
- `crates/pawffice_pyo3`: the Python binding. It only converts types and errors.
- `crates/pawffice_cli`: the `pawffice` command. It only handles arguments, output and exit codes.
- `python/pawffice`: the Python package, with hand-written type stubs. Update the stubs with every binding change.

Reader crates depend on core, never the reverse. Core has no slide or sheet concepts, only pages with a `kind`.

## Check commands

Run every check through `just`. CI calls the same recipes, so change a check in the `justfile`, not in a workflow file.

Run `just check` before calling a task done. It runs everything a pull request must pass.

| Command                        | What it does                                          |
| ------------------------------ | ----------------------------------------------------- |
| `just check`                   | All the checks below, except fuzzing                  |
| `just fmt-check`               | Rust formatting                                       |
| `just lint`                    | Clippy, with warnings as errors                       |
| `just test`                    | Rust tests                                            |
| `just msrv`                    | Build check on the oldest supported Rust version      |
| `just deny`                    | Dependency licenses, advisories and sources           |
| `just fuzz-check`              | Checks that the fuzz targets still compile            |
| `just py-lint`                 | Python formatting and lint (ruff)                     |
| `just py-types`                | Python type check (pyrefly)                           |
| `just py-test`                 | Builds the binding and runs pytest                    |
| `just fuzz <target> <seconds>` | Fuzzes one target; run it after changing parsing code |

To fix formatting, run `just fmt` for Rust and `just py-fmt` for Python.

- Ask the user before changing the ruff rules. `per-file-ignores` can be adjusted, especially for test files.
- Check a changed snapshot against the source document before accepting it.
- Keep every input that crashed the fuzzer as a regression test.

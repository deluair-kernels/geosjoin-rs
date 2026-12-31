#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -d .github/workflows ]] && find .github/workflows -type f \( -name '*.yml' -o -name '*.yaml' \) -print -quit | grep -q .; then
  echo "Hosted workflows are forbidden" >&2
  exit 1
fi
if git ls-files | grep -E '(^|/)(\.(status|prompt\.txt|runner\.sh|run\.log|events\.jsonl|last\.md)|.*\.DONE|target/.*|__pycache__/.*)$'; then
  echo "Tracked runner or build files" >&2
  exit 1
fi
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked
cargo build --release --locked --bins
clang -std=c11 -Wall -Wextra -Werror -O3 benchmarks/reference.c -lm -o target/reference
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-$(getconf _NPROCESSORS_ONLN)}"
export UV_CACHE_DIR="${UV_CACHE_DIR:-$PWD/target/uv}"
uv run --no-project --python 3.12 --with numpy --with scipy --with pyarrow --with pyshp python benchmarks/check.py

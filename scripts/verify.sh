#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -d .github/workflows ]] && find .github/workflows -type f \( -name '*.yml' -o -name '*.yaml' \) -print -quit | grep -q .; then
  echo "Hosted workflows are forbidden" >&2
  exit 1
fi
if git ls-files | grep -E '(^|/)(\.(status|prompt\.txt|runner\.sh|run\.log|events\.jsonl|last\.md)|.*\.(DONE|log|dta)|target/.*|__pycache__/.*|\.github/workflows/.*\.ya?ml)$'; then
  echo "Tracked workflow, runner or build files" >&2
  exit 1
fi
for name in .status .prompt.txt .runner.sh .run.log .events.jsonl .last.md x.DONE target/x __pycache__/x x.log x.dta; do
  git check-ignore -q --no-index "$name" || { echo "Missing ignore rule for $name" >&2; exit 1; }
done
export RUSTFLAGS="${RUSTFLAGS:-} -C target-cpu=native"
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-$(getconf _NPROCESSORS_ONLN)}"
case "$(uname -m)" in
  arm64|aarch64) cpu=-mcpu=native ;;
  *) cpu=-march=native ;;
esac
flags=(-std=c11 -Wall -Wextra -Werror -O3 "$cpu" -pthread)
export CLANG_FLAGS="${flags[*]}"
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked
cargo build --release --locked --bins
clang "${flags[@]}" benchmarks/reference.c -lm -o target/reference
export UV_CACHE_DIR="${UV_CACHE_DIR:-$PWD/target/uv}"
python=/tmp/sota-venv/bin/python
if [[ ! -x "$python" ]]; then python=3.12; fi
uv run --no-project --python "$python" --with numpy==2.6.0 --with scipy==1.18.1 \
  --with pyarrow==27.0.0 --with pyshp==3.2.1 --with shapely==2.2.0 --with pyproj==3.8.0 \
  python benchmarks/check.py

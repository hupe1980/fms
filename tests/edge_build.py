"""Build the edge packages with their own resolved features and check their normal dependencies."""
from pathlib import Path
import subprocess
import sys

target = ["--target", sys.argv[1]] if len(sys.argv) > 1 else []
root = Path(__file__).resolve().parents[1]
tree = subprocess.check_output(
    ["cargo", "tree", "--locked", "-p", "fmsd", "-e", "normal,build", "--prefix", "none",
     "--format", "{p}|{f}", *target], cwd=root, text=True, encoding="utf-8",
)
for line in tree.splitlines():
    package, _, feature_list = line.partition("|")
    name = package.split()[0]
    features = feature_list.removesuffix(" (*)").strip().split(",")
    if name in {"fms-lab", "rcgen", "axum-server", "openadr", "cls-eedi", "fms"}:
        sys.exit(f"Lab or CLI dependency in fmsd: {line}")
    if name == "fms-core" and "sim" in features:
        sys.exit(f"Simulator enabled in fmsd: {line}")
    if name == "energy-api" and "server" in features:
        sys.exit(f"Lab router enabled in fmsd: {line}")

for package in ("fmsd", "fms"):
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", package, "--bins", *target],
                   cwd=root, check=True)

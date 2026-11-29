"""Verify and exercise the exact native release archive with a separately built lab."""
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import zipfile


def verify(archive, lab):
    windows = archive.suffix == ".zip"
    root = archive.name.removesuffix(".zip" if windows else ".tar.gz")
    suffix = ".exe" if windows else ""
    cli, daemon = "fms" + suffix, "fmsd" + suffix
    expected = {f"{root}/{name}" for name in
                (cli, daemon, "README.md", "OPERATOR.md", "CHANGELOG.md", "LICENSE-MIT", "LICENSE-APACHE")}
    with TemporaryDirectory() as tmp:
        target = Path(tmp)
        if windows:
            with zipfile.ZipFile(archive) as package:
                assert all(entry.filename == root + "/" for entry in package.infolist() if entry.is_dir())
                names = [entry.filename for entry in package.infolist() if not entry.is_dir()]
                assert sorted(names) == sorted(expected), names
                for name in names:
                    with package.open(name) as src, (target / Path(name).name).open("wb") as dst:
                        shutil.copyfileobj(src, dst)
        else:
            with tarfile.open(archive, "r:gz") as package:
                assert all(member.name.rstrip("/") == root for member in package.getmembers() if member.isdir())
                files = [member for member in package.getmembers() if not member.isdir()]
                assert sorted(member.name for member in files) == sorted(expected), files
                for member in files:
                    assert member.isfile(), member.name
                    output = target / Path(member.name).name
                    with package.extractfile(member) as src, output.open("wb") as dst:
                        shutil.copyfileobj(src, dst)
                    output.chmod(member.mode & 0o777)

        tests = Path(__file__).resolve().parent
        for script, args in [
            ("installed_examples.py", [target / daemon]),
            ("review_service.py", [target / daemon, "--demo-only"]),
            ("msb_exchange.py", [target / daemon, lab, target / cli]),
        ]:
            subprocess.run([sys.executable, tests / script, *args], cwd=target, check=True)


if __name__ == "__main__":
    verify(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True))

# Windows releases

1. Set the repository Actions secret `EXPLORUST_SIGN_KEY` to the base64 encoding of the PEM private key matching `crates/guard/res/explorust-codesign.cer`. Only the release signing step reads it. Pull requests use a temporary key and discard the installer.
2. Merge the workspace version and lockfile changes. Wait for CI to pass on that commit on main.
3. Tag that commit and push the tag.

```sh
tag="v$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"
git tag -a "$tag" -m "$tag"
git push origin "$tag"
```

4. The Release workflow checks the tag and main CI, builds the Windows binaries, signs every executable, DLL, MSIX and the installer, then checks the certificate and version. It creates a draft with the installer, `latest.txt` (its version, size and SHA-256 digest) and grouped release notes, and verifies the digest of both uploads.
5. Check the draft, test the installer and rollback on Windows 11, then publish. The updater reads `latest.txt` of GitHub's latest stable release, which is never a draft: never replace or remove one of the two files without the other.

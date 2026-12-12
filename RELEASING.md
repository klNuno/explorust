# Windows releases

1. Merge the version change in the workspace manifest and lockfile. Wait for CI to pass on the same commit on main.
2. On the signing machine, check out that commit with a clean working tree. Run `tools/package.sh` with the project signing key and MakeAppx available. Test the installer on Windows 11 and check that rollback works.
3. Stage the signed installer in a draft before pushing the tag. Keep the signing key on the signing machine.

```sh
tag="v$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"
gh release create "$tag" dist/explorust-setup.exe --draft --target "$(git rev-parse HEAD)" --title "$tag" --notes ""
git tag -a "$tag" -m "$tag"
git push origin "$tag"
```

4. The Release workflow checks the tag, CI, installer version, SHA-256 digest and Authenticode signature against the public certificate in the repository. It fills in the download link and groups conventional commit titles since the last stable tag.
5. Check the draft, its one installer and the workflow result before publishing. The updater uses GitHub's latest stable release and skips drafts. To repeat the checks after fixing the draft, run the Release workflow on the same tag.

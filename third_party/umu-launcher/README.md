# umu-launcher (built into Snow Launcher)

`umu-run` is [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher)
by the Open Wine Components contributors, under the GNU General Public
License version 3 (the same text as Snow Launcher's [LICENSE](../../LICENSE)).
Snow builds it into its programs, so users need not install it, and writes it
out to `~/.local/share/snow-launcher/umu/<hash>/umu-run` to run it.

- Version: **1.4.4**
- From: `umu-launcher-1.4.4-zipapp.tar`, release
  [1.4.4](https://github.com/Open-Wine-Components/umu-launcher/releases/tag/1.4.4)
  (SHA-256 of the archive, as GitHub lists it:
  `eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851`)
- SHA-256 of `umu-run`:
  `d0005a58602041229cc467dab03dc0c0b9e8cce09a8145b16b7683244cf17804`
- Source code: <https://github.com/Open-Wine-Components/umu-launcher/tree/1.4.4>

It is a Python zipapp: it needs `python3` on the system.

## Updating it

1. Download the new `umu-launcher-<version>-zipapp.tar` and check its SHA-256
   against the one GitHub lists for the asset.
2. Extract `umu/umu-run` over the file here.
3. Update the version and both hashes above, and `BUNDLED_UMU_SHA256` in
   `crates/snowlauncher-wine/src/runtime.rs` (a test checks they match).
4. Test on a real house, then open the PR.

A package that depends on the distribution's umu-launcher builds without it:
`cargo build --no-default-features`.

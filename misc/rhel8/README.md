# Rio binary for RHEL 8 (no GPU)

Plain binary tarball — no RPM. Built by the `RHEL8 binary` GitHub
Actions workflow inside an AlmaLinux 8 container, so it links against
RHEL 8 system libraries (glibc 2.28). The workflow fails if the binary
requires a newer glibc.

This build is X11-only and has no `wgpu` feature (no RetroArch shader
filters). It is meant for RHEL 8 / AlmaLinux 8 / Rocky 8 machines
without a GPU, using Rio's CPU renderer.

## Install

```sh
tar -xzf rio-rhel8-x86_64.tar.gz
mkdir -p ~/.local/bin ~/.config/rio
install -m 0755 rio-rhel8-x86_64/rio ~/.local/bin/rio
# Only if you do not already have a Rio config:
cp rio-rhel8-x86_64/config.toml ~/.config/rio/config.toml
rio --version
```

If you already have `~/.config/rio/config.toml`, add this instead of
copying the example:

```toml
[renderer]
use-cpu = true
```

Without `use-cpu`, Rio tries the Vulkan backend and will fail or show
a blank window on a machine with no GPU / Vulkan driver. The CPU
renderer is experimental: solid quads + glyphs only (no image
overlays, GPU filters, or advanced underline styles).

## Runtime libraries

The binary dynamically links RHEL 8 system libraries, mainly
fontconfig, freetype, libxcb, libX11, and libxkbcommon. On a desktop
install these are already present. On a minimal install:

```sh
sudo dnf install fontconfig freetype libxcb libX11 libxkbcommon libxkbcommon-x11
```

Check with `ldd ~/.local/bin/rio` — every line should resolve.

## Terminfo

Optional, so `TERM` can be `xterm-rio` instead of the
`xterm-256color` fallback:

```sh
tic -xe xterm-rio,rio rio-rhel8-x86_64/rio.terminfo
```

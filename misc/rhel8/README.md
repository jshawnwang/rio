# Rio binary for RHEL 8 (no GPU)

Plain binary tarball — no RPM. Built by the `RHEL8 binary` GitHub
Actions workflow inside an AlmaLinux 8 container, so it links against
RHEL 8 system libraries (glibc 2.28). The workflow fails if the binary
requires a newer glibc.

This build is X11-only and has no `wgpu` feature (no RetroArch shader
filters). It is meant for RHEL 8 / AlmaLinux 8 / Rocky 8 machines
without a GPU: it defaults to Rio's CPU renderer, so first run does
not need libvulkan or a Vulkan driver, with or without a config file.

## Install

```sh
wget https://github.com/jshawnwang/rio/releases/download/dev/rio-rhel8-x86_64.tar.gz
wget https://github.com/jshawnwang/rio/releases/download/dev/rio-rhel8-x86_64.tar.gz.sha256
sha256sum -c rio-rhel8-x86_64.tar.gz.sha256
tar -xzf rio-rhel8-x86_64.tar.gz
mkdir -p ~/.local/bin ~/.config/rio
install -m 0755 rio-rhel8-x86_64/rio ~/.local/bin/rio
rio --version
rio
```

No config file is required: this build defaults to the CPU renderer
(the bundled `config.toml` example just makes that explicit). Only
set `use-cpu = false` under `[renderer]` if the machine actually has
a working Vulkan driver and you want the GPU backend. The CPU
renderer is experimental: solid quads, glyphs, and image overlays
(kitty/sixel/iTerm2), but no GPU filters or advanced underline
styles.

## Runtime libraries

The binary dynamically links RHEL 8 system libraries, mainly
fontconfig, freetype, libxcb, libX11, and libxkbcommon, and dlopens
the usual X11 client libraries (libXi, libXcursor, libXrandr,
libXext, libXfixes) at startup. On a desktop install these are
already present. On a minimal install:

```sh
sudo dnf install fontconfig freetype libxcb libX11 libxkbcommon libxkbcommon-x11 libXi libXcursor libXrandr libXext libXfixes
```

Check with `ldd ~/.local/bin/rio` — every line should resolve.

## Terminfo

Optional, so `TERM` can be `xterm-rio` instead of the
`xterm-256color` fallback:

```sh
tic -xe xterm-rio,rio rio-rhel8-x86_64/rio.terminfo
```

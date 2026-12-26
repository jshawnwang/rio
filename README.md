<!-- LOGO -->
<h1>
<p align="center">
  <img src="https://rioterm.com/assets/rio-logo.png" alt="Rio terminal logo" width="128">
  <br>Rio Terminal
</h1>
  <p align="center">
    Rio is a modern terminal built to run everywhere.
    <br />
    <a href="#about">About</a>
    ·
    <a href="https://rioterm.com/docs/install">Install</a>
    ·
    <a href="https://rioterm.com/docs/config">Config</a>
    ·
    <a href="https://github.com/raphamorim/rio/blob/main/CHANGELOG.md">Changelog</a>
    ·
    <a href="https://github.com/sponsors/raphamorim">Sponsor</a>
  </p>
</p>

Documentation: [rioterm.com](https://rioterm.com).

## Download (fork builds: RHEL 8 / no-GPU, Windows)

**Formal fork releases:** [latest release](https://github.com/jshawnwang/rio/releases/latest)
(one release with RHEL8 + Windows archives and checksums).
Rolling dev builds between formal releases are below.

> This repository is a fork of [raphamorim/rio](https://github.com/raphamorim/rio).
> The downloads below are this fork's own builds, not upstream releases:
> a plain binary tarball for RHEL 8 / AlmaLinux 8 / Rocky 8 (glibc 2.28),
> X11-only, CPU renderer by default, so first run needs no GPU, no
> libvulkan, and no config file; and a portable zip for Windows x86_64
> (MSVC, wgpu). They are rolling prereleases (RHEL8 = `dev`, Windows = `dev-windows`), replaced on every build of `main` — not formal releases.

```sh
wget https://github.com/jshawnwang/rio/releases/download/dev/rio-rhel8-x86_64.tar.gz
wget https://github.com/jshawnwang/rio/releases/download/dev/SHA256SUMS.txt
sha256sum -c SHA256SUMS.txt
tar -xzf rio-rhel8-x86_64.tar.gz
mkdir -p ~/.local/bin
install -m 0755 rio-rhel8-x86_64/rio ~/.local/bin/rio
rio --version
rio
```

`rio --version` identifies the exact dev build, e.g.
`rioterm 0.6.0-pr17-12180730` (base version, merged PR, build time).
Runtime libraries and details: [misc/rhel8/README.md](misc/rhel8/README.md).

Windows (x86_64, MSVC, wgpu): a portable zip (same contents also as `rio-windows-x86_64.tar.gz` for tar workflows) — no installer. `rio.exe` ships with the bundled ConPTY pair beside it; keep `conpty.dll` and the `x64`/`arm64` `OpenConsole.exe` hosts next to `rio.exe`. Details: [misc/windows/conhost/README.md](misc/windows/conhost/README.md).

```powershell
Invoke-WebRequest https://github.com/jshawnwang/rio/releases/download/dev-windows/rio-windows-x86_64.zip -OutFile rio-windows-x86_64.zip
Invoke-WebRequest https://github.com/jshawnwang/rio/releases/download/dev-windows/SHA256SUMS.txt -OutFile SHA256SUMS.txt
Get-FileHash rio-windows-x86_64.zip  # compare with SHA256SUMS.txt
Expand-Archive rio-windows-x86_64.zip
.\rio-windows-x86_64\rio.exe --version
.\rio-windows-x86_64\rio.exe
```

For other platforms, use the upstream install options linked above.

## Linux IME (X11): ibus / fcitx

On Linux X11, Rio reaches ibus/fcitx through the XIM bridge, so the input
method is selected by the `XMODIFIERS` environment variable — Rio has no IME
setting of its own, and `GTK_IM_MODULE` does not affect Rio (it is not a GTK
app). If `XMODIFIERS` is unset or wrong, Rio falls back to compose sequences
only and CJK input silently does nothing, so check the setup:

```sh
# 1. The IME daemon must run its XIM server (ibus example):
ibus-daemon -drx
xprop -root XIM_SERVERS   # should list @server=ibus

# 2. Point XMODIFIERS at it BEFORE starting Rio; restart Rio after changing it:
export XMODIFIERS=@im=ibus
rio
```

For fcitx, use `export XMODIFIERS=@im=fcitx` instead. The trigger key
(e.g. Ctrl+Space) and the engine (e.g. Chewing, Pinyin) are configured in
the IME's own setup (`ibus-setup` / fcitx config), not in Rio. When Rio
falls back while an XIM server is available, it prints a warning naming
this fix to stderr, so launching Rio from a terminal shows why IME input
does nothing.

## Supporting the Project

If you use and like Rio, please consider sponsoring it: your support helps to cover the fees required to maintain the project and to validate the time spent working on it!

[![Sponsor Rio terminal](https://img.shields.io/github/sponsors/raphamorim?label=Sponsor%20Rio&logo=github&style=for-the-badge)](https://github.com/sponsors/raphamorim)

## Packaging

[![Packaging status](https://repology.org/badge/vertical-allrepos/rio-terminal.svg?columns=3)](https://repology.org/project/rio-terminal/versions)

> Demo with split and CRT on MacOS

![Demo Rio 0.2.0 on MacOS](https://rioterm.com/assets/posts/0.2.0/demo-rio.png)

> Demo with blurred background on Linux

![Demo blurred background](https://rioterm.com/assets/demos/demos-nixos-blur.png)

> Demo of Rio running on a Steam Deck

![Demo of Rio running on a Steam Deck](https://rioterm.com/assets/demos/demo-flatpak-steamdeck.jpg)

## Minimal stable rust version

Rio's MSRV is 1.100.0.

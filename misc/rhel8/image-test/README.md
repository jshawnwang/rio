# CPU renderer image test (Gate 0)

Does the CPU-only Rio build (tiny-skia renderer, RHEL 8 / no GPU)
paint terminal images? Rio generally supports kitty, sixel and
iTerm2 graphics, but the CPU renderer is solid quads + glyphs and
image overlay support is unverified. This test settles it on a real
no-GPU machine. Stdlib-only python3, no chafa needed.

## Download and run

```sh
mkdir -p rio-image-test && cd rio-image-test
wget https://raw.githubusercontent.com/jshawnwang/rio/main/misc/rhel8/image-test/rio-image-test.py
rioterm --version
clear; python3 rio-image-test.py kitty
clear; python3 rio-image-test.py sixel
clear; python3 rio-image-test.py iterm2
```

If no card paints, ask the terminal directly:

```sh
python3 rio-image-test.py query
```

It prints `TERM`, the kitty graphics query reply (`i=31;OK` means
decoded), and whether DA1 advertises sixel (attribute 4). That
splits "protocol not decoded" from "decoded but not painted".

Run in a plain Rio shell first, not inside tmux or another TUI.
Each run should show a 240x120 card (red/green/blue/yellow quadrants,
white diagonal; see `test-card.png`) between the `---` label lines.

## Report

Per protocol: card visible yes/no/garbled, survives scroll and
resize, any CPU spike. Note the Rio version and whether
`[renderer] use-cpu` is set in `~/.config/rio/config.toml`
(the RHEL 8 build defaults to CPU with no config).

## Reading the result

- A protocol paints: terminal-graphics image path works on CPU Rio.
- None paint: CPU renderer needs an image-overlay slice before
  image-based features can rely on it.

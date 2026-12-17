# X-window capture protocol (private, v1)

Rio can show a live, view-only copy of an X11 window inside a
rectangle of the terminal grid. The program running in the pane
asks; Rio captures the window itself (XComposite + XDamage +
XShm) and draws it over the cells. Image frames never travel
through the PTY.

This is a private protocol between Rio and a cooperating program
(for example a terminal multiplexer that owns the pane layout).
It is not a standard and may change.

## Requests

All requests are APC sequences:

```
ESC _ XW;v=1;op=<op>[;key=value...] ESC \
```

| op      | keys                                          | meaning |
|---------|-----------------------------------------------|---------|
| `query` | —                                             | Is capture supported here? |
| `start` | `xid`, `col`, `row`, `cols`, `rows`           | Start capturing X window `xid` into the cell rect |
| `rect`  | `col`, `row`, `cols`, `rows`, `hidden=0\|1`   | Move/resize/hide the capture rect |
| `stop`  | —                                             | End capture on this pane |

The rect is in terminal cells, 0-based, relative to the panel
grid. `xid` is decimal or `0x` hex. Unknown keys are ignored;
malformed requests (wrong version, unknown op, `start` without a
non-zero `xid` or with an empty rect) are dropped silently.

## Replies

Only `query` is answered, on the same PTY:

```
ESC _ XW;v=1;op=ack;ok=1 ESC \
ESC _ XW;v=1;op=ack;ok=0;reason=unsupported ESC \
```

`unsupported` means capture is not compiled in or no X display
is named. `start`, `rect`, and `stop` are never acked — neither
success nor failure (unsupported session, unknown window, Rio's
own window, user refused the confirmation). An asynchronous ack
would arrive while the client program is running its UI and leak
into it as typed input, so the confirmation dialog and the
capture appearing (or not) are the feedback. A terminal that
does not implement this protocol never replies, so clients
should probe with `query` and a timeout.

`query` is answered synchronously in parser order, so a client
may fence the probe with a DA1 request (`CSI c`) in the same
write and stop reading at the DA1 reply. The query answer is
coarse — capture compiled in and `DISPLAY` set — so `ok=1` means
"capture may work here"; `start` still has the final say (for
example a native Wayland session with `DISPLAY` set for XWayland
clients acks `ok=1` to `query`, and its `start` silently does
nothing).

## Confirmation and trust

Before the first capture of a window, Rio shows a confirmation
dialog with the window's title, class, and size — fetched by Rio
over its own X connection, never taken from the request — and
only captures after the user accepts (`y`/Enter; `n`/Esc
refuses). Starting capture of a different window asks again.

Rio cannot tell which program in the pane sent a request; the
dialog is the gate. A multiplexer that wants owner-only control
should strip `XW` sequences from pane output and emit them
itself only after its own user picks a window.

## Behavior

- View-only: no input is ever injected into the captured window.
- The window stays where it is (composite redirect, automatic
  mode): moving, occluding, or switching workspace keeps the
  capture live. A minimized window may freeze on its last frame.
- Resizing the window re-fits the capture; closing it ends the
  capture and clears the rect. `stop`, pane close, and tab close
  also end it. Captures in background tabs do not paint.
- Frames are damage-driven and capped at about 12 fps; a static
  window costs no redraws. Frames are scaled host-side to fit
  the rect (letterboxed, aspect preserved, at most 1920×1200).
- Wayland sessions and missing `DISPLAY` refuse honestly:
  `query` acks `reason=unsupported` and `start` does nothing.
  Nothing is faked.

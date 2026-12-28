# Testing on hardware

Automated tests can't use Bluetooth, so changes under `platform/` need a
run on real computers. You need the **main computer** (runs Omniput) and at
least one **target** (another computer or a phone). Start with no existing
pairing between them.

## Windows main computer

In PowerShell, in the folder holding `omniput.exe`:

    .\omniput.exe check
    .\omniput.exe pair

- `check` says "This PC can act as a Bluetooth keyboard and mouse."
- `pair` starts Omniput with an amber icon in the notification area (it may
  be under the ^ arrow). On the target, add a Bluetooth device, choose this
  PC's name and accept the prompts on both. Expect "Paired with NAME".

Then the [switching](#switching) and [failure](#failures) checks, and:

| Do | Expect |
|---|---|
| Win key, Alt+Tab, Ctrl+Esc while on the target | they act on the target |
| While on the target, Ctrl+Alt+Del, then Cancel | input is back on the main PC, nothing stuck |
| While on the target, end Omniput in Task Manager | the main PC's keyboard and mouse work at once |
| Quit from the tray, run `.\omniput.exe` again | the target reconnects within seconds, no new pairing |
| Click the tray icon | each computer and its status; Switch to; Pair a new computer |
| `.\omniput.exe forget 2` | the computer is gone; the running app follows within 2 s |
| `.\omniput.exe install`, then sign out and in | Omniput starts by itself; `uninstall` undoes it |

The log is `%LOCALAPPDATA%\Omniput\omniput.log`.

## Linux main computer

Stop anything else that uses the Bluetooth keyboard channels first.

    sudo omniput setup
    sudo omniput pair       # add this computer from the target, compare codes
    sudo omniput run        # "Connected to NAME (Ctrl+Alt+2)"

Then the [switching](#switching) and [failure](#failures) checks, and:

| Do | Expect |
|---|---|
| Touchpad: move, two-finger scroll, tap, two-finger tap, click | move, scroll, left, right, click on the target |
| Ctrl+C while on the target | the keyboard and mouse work here at once |
| `sudo omniput install`, then open Omniput from the menu | tray icon; `systemctl status omniput` shows it running as `omniput` |
| Reboot | the service and the tray come back by themselves |
| `sudo omniput uninstall`, `sudo omniput undo` | service gone; Bluetooth back to normal |

The service's log: `journalctl -u omniput -n 100`.

## Switching

| Do | Expect |
|---|---|
| Ctrl+Alt+2 | after you release the keys: "Now on NAME"; typing, mouse, clicks and scrolling go to the target, and the main computer sees nothing |
| Ctrl+Alt+1 | back on the main computer |
| Hold Shift, press Ctrl+Alt+2, keep holding Shift | no switch until Shift is released |
| Start holding a letter on the target, then press Ctrl+Alt+1 | the letter stops repeating at once |
| Num Lock and Caps Lock on the target | the target's state changes, not the main computer's |

## Screen edges

Open **Computer layout...** from the tray menu, drag a target to the
left, and save. On Linux this needs an X11 session.

| Do | Expect |
|---|---|
| Push the pointer against the bottom half of the left edge | switches to that target; its pointer appears at its right edge |
| Push against the top half of the left edge, or a corner | nothing; the desktop's own hot corner still works |
| In the layout window, click the top half of the left edge, save, try again | now the top half switches and the bottom half doesn't |
| Ctrl+Alt+1, then keep pushing left without moving away | nothing; move away from the edge and push again to switch |
| Drag a window against the edge with the button held | nothing switches |
| Two monitors side by side: push against the edge between them | the pointer moves to the other monitor; no switch |
| Turn the target off, then push against its edge | "Could not reach NAME"; input stays here |
| Linux on Wayland | the layout window says edges don't switch; hotkeys work |

## Failures

| Do | Expect |
|---|---|
| Turn the target's Bluetooth off, then press its hotkey | after about 6 s, "Could not reach NAME"; input stays |
| While on the target, turn its Bluetooth off | input comes back, with a lost-connection note |
| Restart the target | it reconnects on its own |

## Reporting results

Say which operating systems were on both sides, the Bluetooth adapter if
you know it, what didn't match, and the log. Logs hold events and computer
names, never keys; remove names you'd rather not share.

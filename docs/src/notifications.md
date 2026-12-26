# Notifications

When a terminal starts needing you, Odnu sends a desktop notification: through
`notify-send` on Linux, `osascript` on macOS, and Windows' own notifications from WSL.
A question, a permission prompt, an error, a program that failed, a notification of
its own (OSC 777) and an agent that's done each send one, once. The same thing again
within 10 seconds sends no second one, since whoever answered is there. Nor does a
program that ends or finishes within 3 seconds of you typing into it, the window an
`odnu wrap` ran in being closed, or the reviewer agent finishing a review (its answers
come as notes). On Linux it takes a display: a server started over SSH sends none.

Its title says which terminal needs you, where and for what: "claude in syncircles
needs your permission", with the project the sidebar puts the terminal under, and the
machine when it isn't this one. Its text is what the program said.

```toml
# ~/.config/odnu/config.toml
[notify]
# desktop = false     # no desktop notifications
# reasons = ["blocked", "notice"]
#                     # only these (default: blocked, error, exited, notice,
#                     # overlap and done; bell is the one left out)
# command = ["sh", "-c", "curl -s -H \"Title: $ODNU_TITLE\" -d \"$ODNU_BODY\" ntfy.sh/a-name-no-one-would-guess"]
#                     # run for each one too, with ODNU_TITLE, ODNU_BODY,
#                     # ODNU_REASON, ODNU_KIND, ODNU_ID, ODNU_NAME, ODNU_LINK
#                     # and, for a terminal on another machine, ODNU_MACHINE set
# machines = false    # not for the other machines' terminals
# outside = true      # for Claude Code in a window of its own too, which tells you
#                     # there itself
# phone_after = 120   # a phone hears of it once nobody has typed here for this many
#                     # seconds (0: at once)
```

That command sends each one to your phone through [ntfy](https://ntfy.sh). Anyone who
knows a topic's name there can read it, so pick one no one would guess, or run your
own. The words reach a command, and the desktop, as arguments or in the environment,
never inside a script: nothing a program says can make them run anything.

**On your phone.** One that is paired with Odnu buzzes for the same things while you're
away from the computer, once you [turn that on](phone.md#told-when-an-agent-needs-you)
there, with no command to set up.

Pairing a phone sends one on the computer too, whatever `reasons` says, so you know when
it wasn't you. Its `ODNU_REASON` is `phone`, and it names no terminal.

The server reads this when it starts: after a change, `odnu server stop`, and the next
`odnu` starts one that has it, your terminals still running. `odnu server status` says
where notifications go (`"notify": ["notify-send", "phone"]`). To see one:

```sh
odnu run --bg --name try -- sh -c "printf '\033]777;notify;Odnu;Is this on?\007'; sleep 60"
```

macOS shows them as Script Editor's, and Windows as Windows PowerShell's: if none
appear, check that their notifications are allowed.

**Clicking one, on WSL**, shows its terminal in a window Odnu keeps for this. The first
click opens the window. Each one after shows its terminal there, over whatever is open in
it, and brings the window to the front. It's the same TUI as in your other windows: leave
it with Ctrl-b `d`, and the next click opens it again. If the terminal is gone by then,
the window says so.

Each notification carries a link to its terminal, `odnu:terminal/SESSION/ID`, and Odnu
tells Windows, for your Windows user, that `odnu:` links open in this distro (in the
registry, under `HKCU\Software\Classes\odnu`). `odnu` gets the link, run through your
login shell, and has Windows Terminal open the window or bring it forward by its name:
`odnu`, or `odnu-SESSION` for a session you named. Where Windows Terminal or WSL's own
`wslg.exe` is missing, each click opens Odnu in a window of its own instead.

On Linux and macOS, clicking does nothing new yet; a `command` of your own gets the link
as `ODNU_LINK`, for `odnu ui "$ODNU_LINK"`.

The terminals of the [other machines](other-machines.md) in the config are notified here
too ("claude in app on box has a question"): the server follows each one while it runs,
reaching it as the TUI does and trying again when it goes away, and `odnu server status`
says how each is (`"notify_machines": {"box": "up"}`). What needs you there when it
answers, it doesn't tell you of again. A machine whose own server notifies too, on a
desktop of its own or through a `command`, still does: give a phone command to one of
them only.

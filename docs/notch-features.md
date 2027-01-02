# Notch features: the groundwork

The rules are in `cd_core` and have tests. A small Windows part is in `cd_win`. **Nothing in the app uses them yet.** Nothing runs until something asks for it, and nothing checks over and over.

| Feature | Rules | Windows part |
|---|---|---|
| Timers, stopwatch, reminders | `clocks` | `alarm` |
| File shelf | `shelf` | `shelf` |
| Clipboard history | `clipboard` | `clipboard` |
| Pop-ups | `alerts` | `alerts` |
| Window previews for the dock | `previews` | `previews` |

## Timers, stopwatch and reminders

They are saved as moments in real time, not as time that is left. So they stay right after a restart or sleep. Windows rings once at the next moment. It does not wake the PC: what was due while it slept rings right after waking, and says how late it is. When the app was not running, that happens when it starts.

## File shelf

- It only remembers where files are. It never copies, moves or deletes them.
- Each file also has a number from its drive. With it a file is found again after it was renamed or moved on the same drive. Network drives may give no number, and a file moved to another drive counts as gone.
- On an unplugged drive a file is shown as away, not as gone.
- Other programs may copy or link to a file from the shelf, but never move it. So dragging to Explorer makes a copy, even on the same drive.
- Only real files can be put down. Text, and mails from Outlook, are refused.

## Clipboard history

**Choice: in memory only, and off by default.** It is empty again after the app closes.

- Encrypting it on disk with Windows' own protection (DPAPI) keeps out other accounts and a stolen drive. It does not keep out other programs of the same user, which can ask Windows to decrypt it too. That is the likelier danger.
- Not every program marks its passwords. Anything missed would then stay on disk for a long time.
- If keeping it over a restart is wanted later, pinned entries alone would be a smaller risk.

It leaves out everything that is marked with `ExcludeClipboardContentFromMonitorProcessing`, `Clipboard Viewer Ignore`, or `CanIncludeInClipboardHistory` set to 0. It cannot recognise a password that has no mark.

The limits are 50 entries, 32 MB together and 8 MB for one. Copied files are not kept, only texts and pictures. Nothing that was copied goes to the log.

## Pop-ups

For the volume, a Bluetooth device that connects, the charger, and the battery at 20, 10 and 5 percent. Starting the app shows nothing. Many headsets tell their battery some seconds after connecting, and some never do. So after a Bluetooth change, and only then, the app looks four times within 12 seconds.

## Window previews

Windows draws them, so the app never sees what is in the windows. Windows always puts them on top of everything else in our window. So no text or button can cover a picture, and its corners stay square.

## Tested how

`crates/win/tests/features.rs` uses the real clipboard, mouse and windows, on the build machine only.

Not tried on a real PC: Bluetooth devices, the charger, a low battery, sleep, USB sticks, network drives, and dragging to or from Explorer and browsers.

## For the morning

Not researched yet, because it needs the web:

1. **Lyrics**: a free source that an open-source app may use, and whether the lyrics themselves are licensed.
2. **Discord**: answering from a notification, and showing who talks, within Discord's terms.
3. **Android texts with replies over Bluetooth**, above all from Samsung phones.

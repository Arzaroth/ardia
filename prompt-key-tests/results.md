# What keys do in the prompts: Chromium's today, ours after the change

"Today" is tested with real key presses in Ardia on Windows (main ea6ec69762) and Linux (0.2.53-nightly.5), on 2026-12-22.
"Ours" is written and has tests, but isn't tried in a built app yet. "Page" means the site gets the key.

| Prompt | Key | Chromium's today | Ours after the change | |
| --- | --- | --- | --- | --- |
| Permission | on opening | the prompt has the keyboard, no button focused | same | kept |
| Permission | Enter, Space | nothing until a button is focused, then press it (1) | same (2) | kept |
| Permission | Escape | closes it, no lasting answer | same | kept |
| Permission | Tab | close button, then the other buttons, round and round | same | kept |
| Permission | Shift+Tab | last button, then backwards | same | kept |
| Permission | Arrows | nothing at first; between the two buttons once one is focused (3) | same | kept |
| Device chooser | on opening | Cancel | same | kept |
| Device chooser | Enter, Space | cancels | same (2) | kept |
| Device chooser | Escape | cancels | same | kept |
| Device chooser | Tab | help, Cancel, round and round; skips a greyed-out Connect | same | kept |
| Device chooser | Arrows | nothing with an empty list; pick a device in a filled one (3) | same | kept |
| Card | on opening | page | same | kept |
| Card | Enter, Space, Escape, arrows | page, until the prompt is clicked or reached with Tab | same | kept |
| Card | Tab from the page | close button, then the others, never back to the page | same | kept |
| Card | Shift+Tab from the page | last button | same | kept |
| Card | after a click | Save focused; Enter and Space close it; Escape closes it; arrows and Tab move | same (2) | kept |
| Password | all keys | Windows, Linux: no prompt at all | new prompt, same keys as the card prompt | new |

1. Enter on the close button is tested. Enter and Space on the other permission buttons are from the source.
2. Our buttons act when Enter is let go, Chromium's when it is pressed.
3. From the source. Tested: nothing happens before a button is focused, or with an empty list.

## Differences from Chromium that we keep
- Someone typing in the address bar keeps the keyboard. From the source, Chromium's prompt takes it.
- A Space held from before the prompt does nothing when let go. In Chromium it pressed Cancel in the device chooser.
- Enter acts when let go, not when pressed.

A held or repeated Enter does nothing in Chromium's prompts either.

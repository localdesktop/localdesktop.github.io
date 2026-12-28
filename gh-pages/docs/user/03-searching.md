---
title: Searching
description: Find apps, files, settings and words with Super+Space, and add dictionaries and extensions.
---

![Searching on a phone](/img/search-phone.webp#step)

`Super+Space`, or the first button of the dock. Then type a few letters.

## What it finds

![A sum](/img/search-sum.webp#boxed)

- **Apps**, and open windows. Android's apps too, once you [turn them on](/docs/user/changing-settings#settings-on-the-desktop).
- **Settings** and commands, such as **Restart desktop**.
- **Files**, also Android's once they are [connected](/docs/user/sharing-files-with-android), and what you copied before.
- **Sums:** `12*7.5`, `sqrt(2)`.
- **Emoji:** `rocket`, then `Enter` pastes it.

![Android's files aren't connected yet](/img/search-android.webp#boxed)

**Only one source:** its keyword and a space, such as `emoji heart`. **Settings** > **Search** shows the keywords.

## Keys

<Keys>

| Keys | Do |
|---|---|
| `Enter` | The first action: open, paste |
| `Ctrl+Enter` | The second one: copy, show in Files |
| `Right`, `Ctrl+K` | All actions, and more to read |
| `Tab` | Only this group |
| `Esc` | Back, or close |

</Keys>

With a finger: tap, or touch and hold for all actions.

![All actions of an entry](/img/search-actions.webp#boxed)

## Add a dictionary

A text file with a tab between word and text, such as `team.tsv`:

```text
standup	https://example.com/standup
OKR	Objectives and key results
```

Put it where **Settings** > **Search** > **Open the folder** leads. `Enter` pastes the text or opens the address.

![The Search page](/img/search-settings.webp#boxed)

A folder of pictures works too, such as your company's emoji. The name of the file is the word.

![A folder of pictures](/img/search-pictures.webp#boxed)

<Clip src="/img/search-dictionary.mp4">

![A dictionary of your own](/img/search-dictionary.webp)

</Clip>

## Get extensions

**Settings** > **Search**, below **Store**:

- **Get:** only data.
- **Install:** a program, which can read your files, like any app.
- **Add from Git:** the address of a repository.

[Write your own](/docs/developer/writing-a-search-extension).

## What doesn't work

- **Words inside of files** aren't found.
- **Pictures** can't be pasted into apps that only take text.

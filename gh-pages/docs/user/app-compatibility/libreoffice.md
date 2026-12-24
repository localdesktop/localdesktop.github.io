---
title: LibreOffice
description: Install LibreOffice in Local Desktop to write documents, edit spreadsheets and make slides on your Android phone or tablet, and open files from your Android storage.
---

LibreOffice is the full office suite you know from PCs: **Writer** for documents, **Calc** for spreadsheets, **Impress** for slides, plus Draw and Math. It opens and saves Microsoft Office files (`.docx`, `.xlsx`, `.pptx`), so you can work on the same files on your phone and on a PC.

![A document in LibreOffice Writer](/img/libreoffice.webp#boxed)

## Install

```bash
sudo pacman -Syu libreoffice-fresh
```

It's about 500 MB once installed. Writer, Calc and Impress are then in **Applications**.

There are two versions: `libreoffice-fresh` has the newest features, `libreoffice-still` is the older, more conservative one. Pick one, they can't be installed together.

## Open your files

Tap a document in **Files**, and it opens in LibreOffice.

For a file on your phone, for example an attachment you downloaded, first give Local Desktop [access to your Android storage](/docs/user/sharing-files-with-android). Then it's in **Files** under **Android** > **Download**. Save to **Android** > **Documents** if you want to find a file in Android later.

## Convert files without opening them

LibreOffice can convert files from the Terminal, which is handy for turning a document into a PDF:

```bash
libreoffice --headless --convert-to pdf report.docx
```

The PDF is saved in the current folder. It also works for spreadsheets (`--convert-to xlsx`) and many other formats.

## Tips

- **The menus are at the top of the screen**, in the menu bar. On a phone, tap the name of the app there.
- **A phone screen is small for all those toolbars.** Hide what you don't need: **View** > **Sidebar** closes the sidebar, and **View** > **Full Screen** (`Ctrl` `Shift` `J`) is good for reading.
- **The first start takes a while.** LibreOffice is big, so give it 10 seconds or more. It's faster after that.
- **The layout of a Word file moves around?** Documents made on Windows often use Microsoft's fonts, which Linux doesn't have. Arial, Times New Roman and Courier New already have same-size replacements (the Liberation fonts). For Calibri and Cambria, the defaults in many Office versions, install their replacements: `sudo pacman -Syu ttf-carlito ttf-caladea`.

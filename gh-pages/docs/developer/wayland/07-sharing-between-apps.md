---
title: Sharing between apps
description: How the clipboard and drag and drop work in Wayland with offers and pipes, how on-screen keyboards and input methods type into apps, and why screenshots and global shortcuts go through portals.
---

After this page you know how a copied word gets from one app to another, and why a screenshot tool can't just take a screenshot.

## Copying copies nothing

The clipboard is called the **selection**. When you press Ctrl+C, no text leaves the app. The app only makes an offer: "I have something. You can get it as plain text or as HTML."

When you paste, the other app picks one of these types. Only then does the text travel, through a **pipe**: two connected file descriptors, where one side writes and the other reads. The compositor introduces the two apps to each other, and the text goes past it.

![App A offers a type and sets the selection. When app B gets the focus, the compositor passes the offer on. B sends one end of a pipe with receive, the compositor hands it to A with send, and A writes the text into the pipe.](/img/wayland/clipboard.svg)

Why so complicated? Because the one who pastes decides. If you copy ten photos from an image editor and paste them into a text editor, only the file names have to travel. And if you never paste, nothing does.

There is a consequence that surprises people: if the first app ends, its offer is gone. Many desktops have a small program that fetches everything you copy, to keep it alive.

## The clipboard in a real log

`wl-copy` and `wl-paste` are small tools for the terminal. This is `wl-copy hello`, from the point where it has its objects:

```text
 -> wl_data_device_manager#6.get_data_device(new id wl_data_device#3, wl_seat#9)
 -> wl_data_device_manager#6.create_data_source(new id wl_data_source#11)
 -> wl_data_source#11.offer("text/plain")
 -> wl_data_source#11.offer("text/plain;charset=utf-8")
```

The `wl_data_source` is the offer that it is preparing. Next it does something funny: it opens a window of one pixel.

```text
 -> xdg_toplevel#15.set_title("wl-clipboard")
 ...
wl_keyboard#12.enter(6, wl_surface#13, array[0])
 -> wl_data_device#3.set_selection(wl_data_source#11, 6)
```

It needs a serial, and it only gets one with the focus. So it has to have a window for a moment. With the 6 from `enter` it can set the selection. Now it closes the window and waits in the background.

Then `wl-paste` does the same trick with a window, and gets the focus:

```text
wl_data_device#3.data_offer(new id wl_data_offer#4278190080)
wl_data_offer#4278190080.offer("text/plain")
wl_data_offer#4278190080.offer("text/plain;charset=utf-8")
wl_data_device#3.selection(wl_data_offer#4278190080)
 -> wl_data_offer#4278190080.receive("text/plain", fd 7)
```

The compositor creates an object that describes the offer (look at its big number), lists the types, and says: this is the selection. It does so for each app that gets the focus. An app without the focus learns nothing, so it can't watch what you copy.

`wl-paste` asks for plain text and sends one end of its pipe. Back in `wl-copy`, the last step:

```text
wl_data_source#11.send("text/plain", fd 5)
```

It writes "hello" into the file descriptor and closes it. The end of the file tells `wl-paste` that this was everything.

Linux has a second clipboard: text that you only select, and paste with the middle mouse button. It works the same way, with the extension `primary-selection`.

## Drag and drop

Drag and drop is the clipboard with a mouse. The offers, types and pipes are the same.

1. The app sends `start_drag`, with a source and the serial of the press. It can add a surface with a picture, which the compositor moves along with the pointer.
2. While you drag, normal pointer events stop. The app under the pointer gets `wl_data_device.enter` with the offer, then `motion`.
3. That app says which type it would `accept`, and if it would copy or move. The pointer shows it.
4. You let go: `drop`. The app reads the pipe and says `finish`.

The last step is there for moving files. The first app may only delete its file when it knows that the other one has it.

## Typing without keys

Many people type in ways that aren't one key per letter. In Japanese you type how a word sounds and choose from a list. On a phone you swipe over a keyboard on the screen. The program that does this is an **input method**.

It needs to know things that only the app knows: is this a text field? Where is the cursor, so that the list can appear next to it? Which text is around it? So the app describes its text field, with the extension `text-input`. This is Mousepad after somebody typed "h":

```text
zwp_text_input_v3#33.enter(wl_surface#27)
 -> zwp_text_input_v3#33.enable()
 ...
 -> zwp_text_input_v3#33.set_surrounding_text("h", 1, 1)
 -> zwp_text_input_v3#33.set_content_type(0, 0)
 -> zwp_text_input_v3#33.set_cursor_rectangle(3, 28, 0, 20)
 -> zwp_text_input_v3#33.commit()
```

In the other direction, three events bring text:

- **`preedit_string`**: text that isn't final. The app shows it underlined.
- **`commit_string`**: final text to insert.
- **`done`**: the events until here belong together. Apply them now.

An app that knows neither `text-input` nor a toolkit that does can still be used with an on-screen keyboard, but only as if somebody pressed keys.

The input method itself is a separate program, which talks to the compositor through its own extension, or is a part of the compositor. In Local Desktop it is Android's keyboard: the compositor takes the text from Android and passes it on through `text-input`.

## Coming to the front

You click a link in a chat, and the browser should come to the front. But an app may not take the focus by itself, or every advertisement would.

With the extension `xdg-activation`, the chat asks the compositor for a **token**, and proves with a serial that you clicked. It gives the token to the browser, for example in the environment variable `XDG_ACTIVATION_TOKEN`. The browser shows it to the compositor, and may come to the front, because you wanted it.

## What Wayland refuses to do

In X11 every app could take pictures of the screen, react to keys while it was in the background, and click into other windows. In Wayland it can't: there is no request for it. That isn't an oversight. A video player that you downloaded has no business with your password manager.

But screenshots, video calls and global shortcuts are useful. They go through **portals**. A portal is a service of the desktop that the app calls over D-Bus, the usual way for programs on Linux to call each other. The service asks *you* first, and then does the job.

| Portal | For |
|---|---|
| Screenshot, ScreenCast | Taking a picture, sharing the screen in a video call |
| GlobalShortcuts | Keys that work while the app is in the background |
| FileChooser | Opening a file that the app couldn't see otherwise |
| RemoteDesktop | Moving the pointer and typing in other windows |

Why isn't this in the protocol? Because most of it is a question to a person, with a window and a list to choose from. The desktop already has everything for that. It also works the same for apps in a sandbox such as Flatpak.

There are protocols for some of these things, for example `ext-image-copy-capture` for pictures of the screen and `ext-data-control` for the clipboard without focus. They are made for programs that belong to the desktop, such as the portal service itself. A compositor can hide them from everybody else.

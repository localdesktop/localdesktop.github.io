---
title: Talking to the compositor
description: The Wayland wire format from the first byte. Objects, requests and events, files passed over the socket, the registry, versions, round trips and object lifetimes, with a Rust program that lists what your compositor offers.
---

After this page you can read the bytes that an app and a compositor send each other, and you have a program of your own that asks a compositor what it can do.

## The socket

A compositor listens on a Unix socket. That is a special file through which two programs on the same computer can talk.

Its folder is in `$XDG_RUNTIME_DIR`, its name in `$WAYLAND_DISPLAY`. Together they usually give something like `/run/user/1000/wayland-0`. An app connects to it, and from then on both sides can send whenever they like. There is no greeting and no password: who may open the file may talk.

## Objects

The two sides talk about **objects**. If you know object-oriented programming, you know the idea: a window is an object, and so is the mouse pointer.

Each object has a number, its **id**, and a type, its **interface**. The interface says which messages the object understands:

- A message from the app to the compositor is a **request**.
- A message from the compositor to the app is an **event**.

People write them as `interface.message`. `xdg_toplevel.set_title` is a request to an object of the interface `xdg_toplevel`, which is a window. When the number matters it goes in between: `xdg_toplevel#9.set_title`.

At the start there is one object, `wl_display` with the id 1. It is the connection itself. All other objects come from requests, and here is the unusual part: **the app chooses the id of the new object.** It doesn't ask for a window and wait for a number. It says "make a window, and call it 9", and can use 9 in the very next message.

## A message, byte by byte

Every message is made of words of 4 bytes, in the byte order of your computer. Here is a real one. It gives a window its title:

![Object 9, then message 2 with 28 bytes in all, then a text of 13 bytes: its length, the letters, a zero, and three more zeros to fill the last word.](/img/wayland/message-bytes.svg)

The first two words, in green, are the same in every message:

1. The id of the object that the message is for.
2. The size of the whole message in its upper half, and the number of the message in its lower half. That number is the **opcode**. It counts the messages of an interface from 0, in the order in which the protocol lists them.

Nearly every computer stores the lowest byte of a number first. So 9 is written `09 00 00 00`, and in the second word the number of the message comes before the size.

The arguments follow. There are only a few kinds:

| Kind | In the message |
|---|---|
| `int`, `uint` | One word |
| `fixed` | One word: a number times 256. This way 12.5 becomes 3200 |
| `string` | The length with the final zero, the bytes, the zero, then filler until the word is full. A length of 0 means no text at all |
| `array` | The length, the bytes, then filler until the word is full |
| `object` | The id of an existing object, or 0 for none |
| `new_id` | The id that the new object will have |
| `fd` | Nothing at all. See below |

There is one exception. If the protocol can't know what the new object will be, the message says it: a `string` with the interface and a `uint` with the version come before the `new_id`. Only one request needs this, and you will meet it soon: `wl_registry.bind`.

Something is missing in these bytes: what object 9 is, and which arguments to expect. Both sides have to know the protocol, and both have to remember the interface of every object. If one side gets it wrong, everything after it is garbage.

## Files travel next to the bytes

Some things are too big for messages: the pixels of a window, or the text you paste. For those, Wayland passes files.

On Linux an open file is a number in your program, the **file descriptor** or fd. A Unix socket can carry one to another program. The receiver gets a number of its own for the same open file. So one side writes pixels into a file, passes it on, and the other side reads the same memory. Nothing has to be copied through the socket.

The bytes of a message don't mention the file. The receiver keeps a queue of the files that arrived, and takes the next one whenever it reads a message that should come with one.

## Let's write it

Create a library that both our window and our compositor will use:

```bash
cargo new --lib by-hand
cd by-hand
cargo add rustix --features net
```

Rust's standard library has Unix sockets, but it can't send files over them. That is the only thing we need [rustix](https://docs.rs/rustix) for.

Replace what is in `src/lib.rs` with this. It holds one end of a connection, and it can send:

```rust title="src/lib.rs"
use std::{
    collections::{HashMap, VecDeque},
    env,
    io::{IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::{BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
};

use rustix::net::{
    recvmsg, sendmsg, RecvAncillaryBuffer, RecvAncillaryMessage,
    RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags,
};

/// Room for 28 files, as many as libwayland sends at once.
const SPACE: usize = rustix::cmsg_space!(ScmRights(28));

/// One end of a Wayland connection.
pub struct Wire {
    socket: UnixStream,
    received: Vec<u8>,
    /// The files that came with the messages, in order.
    pub files: VecDeque<OwnedFd>,
    /// Which interface each object has.
    pub objects: HashMap<u32, &'static str>,
    /// What the compositor offers: name, interface, version.
    pub globals: Vec<(u32, String, u32)>,
}

pub enum Arg<'a> {
    Uint(u32),
    Int(i32),
    Text(&'a str),
    Fd(BorrowedFd<'a>),
}

impl Wire {
    pub fn new(socket: UnixStream) -> Self {
        Self {
            socket,
            received: Vec::new(),
            files: VecDeque::new(),
            objects: HashMap::from([(1, "wl_display")]),
            globals: Vec::new(),
        }
    }

    pub fn send(&self, object: u32, opcode: u16, args: &[Arg]) {
        let mut body = Vec::new();
        let mut files = Vec::new();
        for arg in args {
            match arg {
                Arg::Uint(value) => body.extend(value.to_ne_bytes()),
                Arg::Int(value) => body.extend(value.to_ne_bytes()),
                Arg::Text(text) => {
                    let length = text.len() as u32 + 1;
                    body.extend(length.to_ne_bytes());
                    body.extend(text.as_bytes());
                    body.push(0);
                    body.resize(body.len().next_multiple_of(4), 0);
                }
                Arg::Fd(file) => files.push(*file),
            }
        }
        let size = 8 + body.len() as u32;
        let mut message = Vec::new();
        message.extend(object.to_ne_bytes());
        message.extend((size << 16 | opcode as u32).to_ne_bytes());
        message.extend(body);
        if env::var_os("HEX").is_some() {
            eprintln!("{message:02x?}");
        }

        let mut space = [MaybeUninit::uninit(); SPACE];
        let mut attachment = SendAncillaryBuffer::new(&mut space);
        if !files.is_empty() {
            attachment.push(SendAncillaryMessage::ScmRights(&files));
        }
        let message = [IoSlice::new(&message)];
        let flags = SendFlags::empty();
        // If the other side hung up, receive() finds out, and why.
        let _ = sendmsg(&self.socket, &message, &mut attachment, flags);
    }
}
```

`send` does exactly what the table above says. The line with `HEX` prints the bytes of each message if you ask for it, which we will do in a moment.

We write each message at once. libwayland collects them, and sends them together when you call `wl_display_flush` or wait for events. People forget that all the time, and then wait for the answer to something they never sent.

Now the other direction. Add this below:

```rust title="src/lib.rs"
pub struct Message {
    pub object: u32,
    pub interface: &'static str,
    pub opcode: u16,
    body: Vec<u8>,
}

impl Message {
    pub fn uint(&mut self) -> u32 {
        let word: Vec<u8> = self.body.drain(..4).collect();
        u32::from_ne_bytes(word.try_into().unwrap())
    }

    pub fn int(&mut self) -> i32 {
        self.uint() as i32
    }

    pub fn text(&mut self) -> String {
        let length = self.uint() as usize;
        let filled = length.next_multiple_of(4);
        let bytes: Vec<u8> = self.body.drain(..filled).collect();
        let end = length.saturating_sub(1);
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

impl Wire {
    /// Waits for the next message. `None` once the other side hung up.
    pub fn receive(&mut self) -> Option<Message> {
        loop {
            if let Some(head) = self.received.first_chunk::<8>() {
                let [a, b, c, d, e, f, g, h] = *head;
                let object = u32::from_ne_bytes([a, b, c, d]);
                let second = u32::from_ne_bytes([e, f, g, h]);
                let size = (second >> 16) as usize;
                if self.received.len() >= size {
                    let interface = self.objects.get(&object).copied();
                    let bytes = self.received.drain(..size);
                    return Some(Message {
                        object,
                        interface: interface.unwrap_or("?"),
                        opcode: second as u16,
                        body: bytes.skip(8).collect(),
                    });
                }
            }
            let mut bytes = [0; 4096];
            let mut space = [MaybeUninit::uninit(); SPACE];
            let mut extra = RecvAncillaryBuffer::new(&mut space);
            let into = &mut [IoSliceMut::new(&mut bytes)];
            let flags = RecvFlags::empty();
            let read = recvmsg(&self.socket, into, &mut extra, flags);
            let count = read.ok()?.bytes;
            if count == 0 {
                return None;
            }
            for part in extra.drain() {
                if let RecvAncillaryMessage::ScmRights(files) = part {
                    self.files.extend(files);
                }
            }
            self.received.extend(&bytes[..count]);
        }
    }
}
```

A socket doesn't care about messages. One read can return half a message, or ten of them. So `receive` collects bytes until the size in the second word says that a message is complete.

## What do you offer?

A new app knows nothing about the compositor. Can it show windows? Is there a keyboard? So the first thing every app asks for is the list of **globals**: things that are there before anybody asks.

The request is `wl_display.get_registry`. It creates an object that sends one event per global, with a number, an interface and a version. If the app wants one, it sends `wl_registry.bind` with that number, and gets an object it can use.

How does the app know that the list is complete? No event says so. It uses a trick that you will see everywhere:

![The app sends get_registry and sync together. The compositor answers with one event per global, then with done. When done arrives, the list is complete.](/img/wayland/connecting.svg)

`wl_display.sync` asks for one event, `done`, and nothing else. Both sides handle messages strictly in order. So once `done` arrives, everything asked before it has been answered too. This is called a **round trip**.

Add the last part of the library:

```rust title="src/lib.rs"
impl Wire {
    /// Connects to the compositor and asks what it offers.
    pub fn connect() -> Self {
        let directory = env::var_os("XDG_RUNTIME_DIR");
        let directory = directory.expect("XDG_RUNTIME_DIR is not set");
        let name = env::var_os("WAYLAND_DISPLAY");
        let name = name.unwrap_or("wayland-0".into());
        let path = PathBuf::from(directory).join(name);
        let socket = UnixStream::connect(path);
        let mut wire = Self::new(socket.expect("No compositor there"));

        let registry = wire.create("wl_registry");
        // wl_display.get_registry
        wire.send(1, 1, &[Arg::Uint(registry)]);
        let callback = wire.create("wl_callback");
        // wl_display.sync
        wire.send(1, 0, &[Arg::Uint(callback)]);
        loop {
            let mut event = wire.receive().expect("It hung up");
            match (event.interface, event.opcode) {
                // wl_registry.global
                ("wl_registry", 0) => {
                    let (name, interface) = (event.uint(), event.text());
                    wire.globals.push((name, interface, event.uint()));
                }
                // wl_callback.done
                ("wl_callback", 0) => return wire,
                _ => {}
            }
        }
    }

    /// The id for a new object: the lowest that is free.
    pub fn create(&mut self, interface: &'static str) -> u32 {
        let is_free = |id: &u32| !self.objects.contains_key(id);
        let id = (1..).find(is_free).unwrap();
        self.objects.insert(id, interface);
        id
    }

    /// Makes an object of a global, if the compositor has it.
    pub fn bind(
        &mut self,
        interface: &'static str,
        version: u32,
    ) -> Option<u32> {
        let global = self.globals.iter().find(|it| it.1 == interface)?;
        let name = global.0;
        let id = self.create(interface);
        let args = [
            Arg::Uint(name),
            Arg::Text(interface),
            Arg::Uint(version),
            Arg::Uint(id),
        ];
        let registry = 2;
        // wl_registry.bind
        self.send(registry, 0, &args);
        Some(id)
    }
}
```

And a program to try it, in `src/bin/globals.rs`:

```rust title="src/bin/globals.rs"
use by_hand::Wire;

fn main() {
    for (name, interface, version) in Wire::connect().globals {
        println!("{name:3} {interface} {version}");
    }
}
```

Run it with `cargo run --bin globals`. This is what Local Desktop answers:

```text
  1 wl_compositor 6
  2 wl_subcompositor 1
  3 wl_shm 1
  4 wl_data_device_manager 3
  5 zwp_primary_selection_device_manager_v1 1
  6 zwp_text_input_manager_v3 1
  7 xdg_wm_base 6
  8 wl_seat 8
  9 wl_output 4
 10 zxdg_output_manager_v1 3
 11 wp_viewporter 1
 12 wp_fractional_scale_manager_v1 1
 13 wp_cursor_shape_manager_v1 1
 14 zwp_relative_pointer_manager_v1 1
 15 zwp_pointer_constraints_v1 1
 16 zwp_pointer_gestures_v1 2
 17 zxdg_decoration_manager_v1 1
 18 org_kde_kwin_server_decoration_manager 1
 19 xdg_activation_v1 1
 20 org_kde_kwin_appmenu_manager 2
```

You have just talked to a compositor without any help. With `HEX=1 cargo run --bin globals` you also see what you said:

```text
[01, 00, 00, 00, 01, 00, 0c, 00, 02, 00, 00, 00]
[01, 00, 00, 00, 00, 00, 0c, 00, 03, 00, 00, 00]
```

Try to read them before you go on. The first is for object 1, it is message 1 and has 12 bytes, and its argument is 2: `wl_display#1.get_registry(new id 2)`. The second is `wl_display#1.sync(new id 3)`.

## Versions

The number after each global is its version. Protocols grow, but only at the end: a new version adds messages, and never removes one or changes its arguments. So old numbers stay valid forever. Only the rules can change: some requests become stricter, and some old events are no longer sent.

The compositor names the highest version it knows. The app binds the highest version that *both* know, and neither side may use anything newer. A lower version is always fine. It means fewer events to handle, which is why this guide binds the lowest one that has what we need.

Everything created from an object has the version of that object. If you bind `wl_seat` version 1, its keyboard has version 1 as well.

## Nobody waits

Look at `send` again: it returns nothing. A request has no result. If it leads to something, an event comes later, and the app does other things in the meantime.

The reason is speed. A round trip means that the compositor has to wake up, work through its messages and answer, and that the app has to wake up again. On the tablet emulator where this guide was made, that took 0.9 ms on average. Opening a window takes dozens of requests, so an app that waited after each one would miss a refresh of the screen or two. Apps send them all at once instead, and wait two or three times.

It also explains how errors work. When an app breaks a rule, the compositor can't return an error code. It sends the event `wl_display.error`, with the object, a number and a text for humans, and **hangs up**. There are no warnings. The mistake is always in something you sent earlier, and the [cheat sheet](/docs/developer/wayland/cheat-sheet#errors-and-what-they-mean) lists the common ones.

## When an object goes away

Many objects are destroyed by a request, such as `wl_surface.destroy`. Others end by themselves: a `wl_callback` is gone after its `done`.

But remember that nobody waits. While the app sends "destroy object 9", the compositor may be sending an event to object 9. The two messages pass each other on the way. So the app has to ignore late events for an object it has destroyed, and it can't use the number 9 for something new yet.

The compositor ends this phase with `wl_display.delete_id(9)`: from now on I will never mention 9 again. Only then the number is free. That is why `Wire` has the list `objects`, and why we only remove an id from it when `delete_id` arrives.

Why use a number again at all? Both sides keep a list with a place for every number, and it would only grow. Gaps are forbidden for the same reason: an app may not use 10 before it has used 9. So `create` takes the lowest free one.

The compositor can create objects too. Its ids start at 4278190080, so if you see such a big number in a log, you know where the object came from.

You can now say anything in Wayland. What is worth saying is in the protocol files, so the next page is about reading those.

//! Small pictures of pictures, made on a thread.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

use egui::{TextureHandle, TextureOptions};

use super::{
    folder::{File, Tools},
    network,
};
use crate::android::desktop::pictures;

/// Larger ones take too long and too much memory.
const MAX_BYTES: u64 = 40_000_000;
const MAX_KEPT: usize = 400;

/// The file, when it was changed, and the size of its picture in pixels.
type Key = (PathBuf, i64, u32);

#[derive(Default)]
struct Work {
    /// Those on the screen that are still to be made.
    wanted: Vec<Key>,
    /// `None` if there is nothing to see in a file.
    done: HashMap<Key, Option<TextureHandle>>,
    running: bool,
}

#[derive(Default)]
pub struct Thumbnails {
    work: Arc<Mutex<Work>>,
    /// What was asked for since the last `update`.
    asked: Vec<Key>,
}

fn lock(work: &Mutex<Work>) -> MutexGuard<'_, Work> {
    work.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Thumbnails {
    pub fn get(&mut self, file: &File, pixels: u32) -> Option<TextureHandle> {
        let is_far = network::server(&file.path).is_some();
        if file.symbol != "picture" || file.size == 0 || file.size > MAX_BYTES || is_far {
            return None;
        }
        let key = (file.path.clone(), file.modified, pixels);
        let texture = lock(&self.work).done.get(&key).cloned();
        self.asked.push(key);
        texture.flatten()
    }

    /// Everything that is on the screen was asked for: make what is missing.
    pub fn update(&mut self, tools: &Tools) {
        let asked = std::mem::take(&mut self.asked);
        let mut work = lock(&self.work);
        if work.done.len() > MAX_KEPT {
            work.done.retain(|key, _| asked.contains(key));
        }
        let missing = asked.into_iter().filter(|it| !work.done.contains_key(it));
        let missing = missing.rev().collect();
        work.wanted = missing;
        if work.wanted.is_empty() || std::mem::replace(&mut work.running, true) {
            return;
        }
        let (work, tools) = (self.work.clone(), tools.clone());
        thread::spawn(move || loop {
            let mut state = lock(&work);
            let Some(key) = state.wanted.pop() else {
                state.running = false;
                return;
            };
            drop(state);
            let image = pictures::draw(&tools.linux.content(&key.0), key.2);
            let texture = image.map(|image| {
                let name = key.0.to_string_lossy();
                tools.ctx.load_texture(name, image, TextureOptions::LINEAR)
            });
            lock(&work).done.insert(key, texture);
            tools.ctx.request_repaint();
        });
    }
}

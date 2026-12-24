//! What was chosen before, which comes first the next time.

use std::{
    collections::HashMap,
    sync::{
        mpsc::{self, Sender},
        Arc,
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::android::desktop::settings;

const NAME: &str = "localdesktop-search";
/// How many it knows at most.
const MOST: usize = 500;
/// After these days a choice counts half as much.
const HALF_LIFE: f64 = 30.0;

#[derive(Clone, Serialize, Deserialize)]
struct Use {
    /// What was typed the last time.
    words: String,
    count: f64,
    /// When that was counted, in days since 1970.
    day: f64,
}

impl Use {
    fn count(&self, today: f64) -> f64 {
        self.count * 0.5_f64.powf((today - self.day) / HALF_LIFE)
    }
}

/// By the source and the id in it.
type All = HashMap<String, HashMap<String, Use>>;

#[derive(Clone)]
pub struct Uses {
    all: Arc<All>,
    saver: Sender<Arc<All>>,
}

/// Those of one source.
pub struct Known<'a> {
    uses: Option<&'a HashMap<String, Use>>,
    today: f64,
}

fn today() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_secs_f64() / (24.0 * 60.0 * 60.0)
}

impl Uses {
    pub fn load() -> Self {
        let (saver, changed) = mpsc::channel::<Arc<All>>();
        thread::spawn(move || {
            while let Ok(all) = changed.recv() {
                settings::save(NAME, &*changed.try_iter().last().unwrap_or(all));
            }
        });
        Self {
            all: Arc::new(settings::load(NAME)),
            saver,
        }
    }

    pub fn of(&self, source: &str) -> Known<'_> {
        Known {
            uses: self.all.get(source),
            today: today(),
        }
    }

    pub fn add(&mut self, source: &str, id: &str, words: &str) {
        let today = today();
        let all = Arc::make_mut(&mut self.all);
        let uses = all.entry(source.into()).or_default();
        let count = uses.get(id).map_or(0.0, |it| it.count(today)) + 1.0;
        let new = Use {
            words: words.into(),
            count,
            day: today,
        };
        uses.insert(id.into(), new);
        if uses.len() > MOST {
            let count = |it: &(&String, &Use)| it.1.count(today);
            let least = uses.iter().min_by(|a, b| count(a).total_cmp(&count(b)));
            let least = least.map(|it| it.0.clone());
            least.and_then(|it| uses.remove(&it));
        }
        let _ = self.saver.send(self.all.clone());
    }
}

impl Known<'_> {
    /// Where something goes that fits this well, the lowest first. The last choice for the same
    /// words is the best, then those used more are before others that fit as well.
    pub fn place(&self, id: &str, words: &str, rank: usize) -> (usize, i64) {
        match self.uses.and_then(|it| it.get(id)) {
            Some(it) => {
                let rank = if it.words == words { 0 } else { rank };
                (rank, -(it.count(self.today) * 1000.0) as i64)
            }
            None => (rank, 0),
        }
    }
}

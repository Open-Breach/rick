//! The turns of the STEP files: one is read at a time, in the order they
//! came, as the reader takes a core and a good deal of memory and cannot be
//! stopped.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use types::CancelToken;

use super::{StepError, WAIT};

/// The most readers that were given up and still run. A file that would
/// come on top waits, and is refused in the end.
const MAX_STUCK: usize = 2;

#[derive(Debug)]
struct Queue {
    /// Those that wait, the first one next.
    waiting: VecDeque<u64>,
    /// The one that reads, and when it loses its turn, if it was given up.
    reading: Option<(u64, Option<Instant>)>,
    /// How many read on after they lost their turn.
    stuck: usize,
    /// The last turn given out.
    last: u64,
}

/// The turns of one reader.
#[derive(Debug)]
pub struct Turns(Mutex<Queue>);

/// The turns of the STEP reader.
pub static TURNS: Turns = Turns::new();

impl Turns {
    /// Nobody reads or waits.
    pub const fn new() -> Self {
        Self(Mutex::new(Queue {
            waiting: VecDeque::new(),
            reading: None,
            stuck: 0,
            last: 0,
        }))
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        let mut queue = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, Some(until))) = queue.reading
            && Instant::now() >= until
        {
            queue.reading = None;
            queue.stuck += 1;
        }
        queue
    }

    /// Waits for a turn, but no longer than `patience` for one of too many
    /// readers to end.
    ///
    /// # Errors
    ///
    /// [`StepError::Cancelled`] when `cancel` fires first, and
    /// [`StepError::Busy`] when too many readers never came to an end.
    pub fn wait(
        &'static self,
        cancel: &CancelToken,
        patience: Duration,
    ) -> Result<Turn, StepError> {
        let id = {
            let mut queue = self.queue();
            queue.last += 1;
            let id = queue.last;
            queue.waiting.push_back(id);
            id
        };
        let mut full = None;
        loop {
            let mut queue = self.queue();
            let refused = if cancel.is_cancelled() {
                Some(StepError::Cancelled)
            } else if queue.stuck >= MAX_STUCK
                && full.get_or_insert_with(Instant::now).elapsed() >= patience
            {
                Some(StepError::Busy)
            } else {
                None
            };
            if let Some(error) = refused {
                queue.waiting.retain(|waiting| *waiting != id);
                return Err(error);
            }
            if queue.stuck < MAX_STUCK
                && queue.reading.is_none()
                && queue.waiting.front() == Some(&id)
            {
                queue.waiting.pop_front();
                queue.reading = Some((id, None));
                return Ok(Turn { turns: self, id });
            }
            drop(queue);
            std::thread::sleep(WAIT);
        }
    }

    /// Nobody waits for the reader with the turn `id` any more: it loses
    /// the turn in `time`, whether it is done or not.
    pub fn give_up(&self, id: u64, time: Duration) {
        let mut queue = self.queue();
        if let Some((reading, until)) = &mut queue.reading
            && *reading == id
        {
            *until = Instant::now().checked_add(time);
        }
    }

    /// How many wait.
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.queue().waiting.len()
    }
}

/// The right to read, given back when it is dropped.
#[derive(Debug)]
pub struct Turn {
    turns: &'static Turns,
    id: u64,
}

impl Turn {
    /// What [`Turns::give_up`] knows it by.
    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut queue = self.turns.queue();
        if queue.reading.is_some_and(|(id, _)| id == self.id) {
            queue.reading = None;
        } else {
            queue.stuck = queue.stuck.saturating_sub(1);
        }
    }
}

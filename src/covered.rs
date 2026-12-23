//! The pictures of an act and the frames of its video, covered away from the act (BUG-318).
//!
//! Covering one monitor reads its text twice and takes seconds. An act only takes the pictures;
//! this module covers them afterwards. Two pictures that are the same, as the one after an act and
//! the one before the next often are, are covered once: the last few covered ones are kept, each
//! under a mark of the uncovered one. No uncovered picture is kept here.

use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::sync::Mutex;

use win32::capture::Bgra;

/// How many covered pictures are kept: the ones before and after an act and one between them.
const KEPT: usize = 3;

struct Kept {
    mark: u64,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// The covered pictures kept. One picture is covered at a time, so a picture asked for twice at
/// once is covered once.
pub(crate) struct Covers {
    marks: RandomState,
    kept: Mutex<VecDeque<Kept>>,
}

impl Covers {
    pub fn new() -> Self {
        Self {
            marks: RandomState::new(),
            kept: Mutex::new(VecDeque::new()),
        }
    }

    /// `shot` covered by the mask. `Err` when it could not be: it is then neither kept nor given.
    pub fn cover(&self, shot: &Bgra) -> Result<Bgra, String> {
        self.cover_with(shot, |shot| crate::mask::cover(shot).map(|_| ()))
    }

    fn cover_with(
        &self,
        shot: &Bgra,
        cover: impl FnOnce(&mut Bgra) -> Result<(), String>,
    ) -> Result<Bgra, String> {
        let mark = self.marks.hash_one(&shot.pixels);
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(same) = kept
            .iter()
            .find(|k| k.mark == mark && k.width == shot.width && k.height == shot.height)
        {
            return Ok(Bgra {
                width: same.width,
                height: same.height,
                pixels: same.pixels.clone(),
            });
        }
        let mut covered = Bgra {
            width: shot.width,
            height: shot.height,
            pixels: shot.pixels.clone(),
        };
        cover(&mut covered)?;
        kept.push_back(Kept {
            mark,
            width: covered.width,
            height: covered.height,
            pixels: covered.pixels.clone(),
        });
        while kept.len() > KEPT {
            kept.pop_front();
        }
        Ok(covered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(value: u8) -> Bgra {
        Bgra {
            width: 2,
            height: 1,
            pixels: vec![value; 8],
        }
    }

    #[test]
    fn the_same_picture_is_covered_once_and_another_one_anew() {
        let covers = Covers::new();
        let mut times = 0;
        for value in [1, 1, 2, 1] {
            let covered = covers
                .cover_with(&shot(value), |s| {
                    times += 1;
                    s.pixels.fill(value + 100);
                    Ok(())
                })
                .expect("covered");
            assert_eq!(covered.pixels, vec![value + 100; 8]);
        }
        assert_eq!(times, 2);
        // The same bytes in another shape are another picture.
        let tall = Bgra {
            width: 1,
            height: 2,
            pixels: vec![1; 8],
        };
        let covered = covers.cover_with(&tall, |_| Err("asked".into()));
        assert_eq!(covered.err().as_deref(), Some("asked"));
    }

    #[test]
    fn a_picture_that_could_not_be_covered_is_not_kept() {
        let covers = Covers::new();
        assert!(
            covers
                .cover_with(&shot(1), |_| Err("unread".into()))
                .is_err()
        );
        assert!(covers.kept.lock().unwrap().is_empty());
        let again = covers.cover_with(&shot(1), |_| Err("unread again".into()));
        assert_eq!(again.err().as_deref(), Some("unread again"));
    }

    #[test]
    fn only_the_last_few_are_kept() {
        let covers = Covers::new();
        for value in 1..=4 {
            covers
                .cover_with(&shot(value), |_| Ok(()))
                .expect("covered");
        }
        assert_eq!(covers.kept.lock().unwrap().len(), KEPT);
        // The first has gone: it is covered again. The last is still there.
        assert!(covers.cover_with(&shot(4), |_| Err("anew".into())).is_ok());
        assert!(covers.cover_with(&shot(1), |_| Err("anew".into())).is_err());
    }
}

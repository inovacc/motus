//! What the person may turn on to see how Motus sees (BACKLOG M-93; operator, 2026-12-18): the grid
//! over the window in front (`indicator.grid`), and the outline of the component an act lands on,
//! from just before the act (`indicator.targets`). Both are off by default, let clicks through and
//! are in no capture, so what Motus reads does not change.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use win32::Rect;
use win32::overlay::Overlay;

use crate::desktop::Desktop;
use crate::grid::Grid;

/// One thing a picture question found, as the person sees it.
type Named = (Rect, String);

/// How often the screen is followed while either is on, and how often the settings are read.
const FOLLOW: Duration = Duration::from_millis(100);
const SETTINGS: Duration = Duration::from_secs(1);
/// How long the mark is up before the act, so that it is seen first.
const LEAD: Duration = Duration::from_millis(350);
/// How long finding the component may hold an act back; past it the act goes on without a mark.
const FIND_MOST: Duration = Duration::from_millis(400);
/// How long a mark stays after the act, and the most it stays when the act's end was never told.
const LINGER: Duration = Duration::from_millis(800);
const MARK_MOST: Duration = Duration::from_secs(60);
/// The largest component outlined as one of several found; a larger one is a list or a page.
const PART_MOST: (i32, i32) = (480, 160);
/// The letters of a name that are shown beside its outline.
const FOUND_NAME_MOST: usize = 28;
/// The outline's colour: the orange of the grid's lit cell.
const INK: win32::border::Rgb = [0xFF, 0x8C, 0x00];

/// Which of the two are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Switches {
    pub grid: bool,
    pub targets: bool,
}

/// Where an act lands, as far as the act itself says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Point(i32, i32),
    /// The control that holds the keyboard focus.
    Focus,
    Control(i64, String),
}

#[derive(Debug, Clone, Copy)]
struct Mark {
    part: Rect,
    until: Instant,
}

/// What the desktop engine tells the thread that draws.
#[derive(Debug, Default)]
pub struct Marks {
    on: AtomicBool,
    /// A component is being looked for: a program that does not answer holds one search, not one for
    /// each act.
    finding: Arc<AtomicBool>,
    mark: Mutex<Option<Mark>>,
    /// What one picture question found, until when it is shown (BACKLOG M-95).
    found: Mutex<Option<(Vec<Named>, Instant)>>,
    /// Counts the searches, so that a slow one never shows its places over those of a later one.
    search: Arc<std::sync::atomic::AtomicU64>,
}

impl Marks {
    fn set(&self, mark: Option<Mark>) {
        *self
            .mark
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mark;
    }

    /// The component marked now.
    fn now(&self) -> Option<Rect> {
        self.mark
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .filter(|mark| Instant::now() < mark.until)
            .map(|mark| mark.part)
    }

    /// Before an act: finds its component, marks it and gives the person a moment to see it. At
    /// once when both are off.
    pub async fn before(&self, place: Option<Place>) {
        if !self.on.load(Ordering::Acquire) {
            return;
        }
        let Some(place) = place else { return };
        // UI Automation asks the program itself, which may not answer.
        if self.finding.swap(true, Ordering::AcqRel) {
            return;
        }
        let finding = Arc::clone(&self.finding);
        let found = tokio::task::spawn_blocking(move || {
            let part = part_at(&place);
            finding.store(false, Ordering::Release);
            part
        });
        let Ok(Ok(Some(part))) = tokio::time::timeout(FIND_MOST, found).await else {
            return;
        };
        self.set(Some(Mark {
            part,
            until: Instant::now() + MARK_MOST,
        }));
        tokio::time::sleep(LEAD).await;
    }

    /// Everything one picture question found, shown at once with its name; none takes them away.
    pub fn found(desktop: &Arc<Desktop>, places: Vec<(String, i32, i32)>) {
        let marks = desktop.marks();
        let search = marks.search.fetch_add(1, Ordering::AcqRel) + 1;
        if places.is_empty() || !marks.on.load(Ordering::Acquire) {
            marks.set_found(None);
            return;
        }
        let desktop = Arc::clone(desktop);
        // UI Automation asks the program itself, which may take its time: the agent does not wait.
        tokio::task::spawn_blocking(move || {
            let parts = places
                .into_iter()
                .map(|(name, x, y)| (small_at(x, y), name))
                .collect();
            let marks = desktop.marks();
            if marks.search.load(Ordering::Acquire) == search {
                marks.set_found(Some((parts, Instant::now() + MARK_MOST)));
            }
        });
    }

    fn set_found(&self, found: Option<(Vec<Named>, Instant)>) {
        *self
            .found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = found;
    }

    fn found_now(&self) -> Option<Vec<Named>> {
        self.found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(parts, _)| parts.clone())
    }

    /// After an act: its mark goes in a moment.
    pub fn after(&self) {
        if let Some(mark) = self
            .mark
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            mark.until = mark.until.min(Instant::now() + LINGER);
        }
    }
}

/// The rectangle of the component at `place`; a point nothing answers for is marked itself.
fn part_at(place: &Place) -> Option<Rect> {
    match place {
        Place::Point(x, y) => Some(win32::uia::rect_of(Some((*x, *y))).unwrap_or(Rect {
            x: *x,
            y: *y,
            width: 0,
            height: 0,
        })),
        Place::Focus => win32::uia::rect_of(None),
        Place::Control(window, selector) => {
            win32::control::screen_rect(win32::window::WindowId(*window), selector)
        }
    }
}

/// The component at a point, or the point itself when what answers for it is a whole list or page.
fn small_at(x: i32, y: i32) -> Rect {
    let point = Rect {
        x,
        y,
        width: 0,
        height: 0,
    };
    win32::uia::rect_of(Some((x, y)))
        .filter(|part| part.width <= PART_MOST.0 && part.height <= PART_MOST.1)
        .unwrap_or(point)
}

/// The picture of everything found: an outline around each part and its name beside it.
fn found_picture(parts: &[Named]) -> Option<(Rect, Vec<u32>)> {
    let outlines: Vec<(Rect, &str)> = parts
        .iter()
        .map(|(part, name)| (win32::overlay::around(*part), name.as_str()))
        .collect();
    let (name_width, name_height) = crate::grid::name_size(FOUND_NAME_MOST);
    let left = outlines.iter().map(|(at, _)| at.x).min()?;
    let top = outlines.iter().map(|(at, _)| at.y).min()?;
    let right = outlines
        .iter()
        .map(|(at, _)| at.x.saturating_add(at.width).saturating_add(name_width))
        .max()?;
    let bottom = outlines
        .iter()
        .map(|(at, _)| at.y.saturating_add(at.height.max(name_height)))
        .max()?;
    let whole = Rect {
        x: left,
        y: top,
        width: right.checked_sub(left)?,
        height: bottom.checked_sub(top)?,
    };
    let (width, height) = size(whole)?;
    let mut pixels = vec![0u32; (width as usize).checked_mul(height as usize)?];
    for (at, name) in outlines {
        let (x, y) = (
            usize::try_from(at.x - left).ok()?,
            usize::try_from(at.y - top).ok()?,
        );
        let (part_width, _) = size(at)?;
        let outline = win32::overlay::outline(at.width, at.height, INK);
        for (n, row) in outline.chunks_exact(part_width as usize).enumerate() {
            let from = (y + n) * width as usize + x;
            for (under, over) in pixels.get_mut(from..from + row.len())?.iter_mut().zip(row) {
                if *over != 0 {
                    *under = *over;
                }
            }
        }
        let name: String = name.chars().take(FOUND_NAME_MOST).collect();
        crate::grid::write_name(
            &mut pixels,
            (width, height),
            (u32::try_from(x).ok()? + part_width, u32::try_from(y).ok()?),
            &name,
        );
    }
    Some((whole, pixels))
}

/// The window the grid goes over: the one in front, when it is shown.
fn front() -> Option<Rect> {
    let window = win32::window::window_info(win32::window::foreground()?.id)?;
    (!window.minimized && window.bounds.width > 0 && window.bounds.height > 0)
        .then_some(window.bounds)
}

/// The middle of `part` as a point of `window`; `None` when it is not over it.
fn middle_in(window: Rect, part: Rect) -> Option<(u32, u32)> {
    let x = part.x.checked_add(part.width / 2)?.checked_sub(window.x)?;
    let y = part.y.checked_add(part.height / 2)?.checked_sub(window.y)?;
    (x < window.width && y < window.height)
        .then(|| Some((u32::try_from(x).ok()?, u32::try_from(y).ok()?)))
        .flatten()
}

/// One of the two pictures: made when it is first needed, drawn only when what it shows changed.
struct Drawn<T> {
    overlay: Option<Overlay>,
    shows: Option<T>,
}

impl<T: PartialEq> Drawn<T> {
    const fn none() -> Self {
        Self {
            overlay: None,
            shows: None,
        }
    }

    fn show(
        &mut self,
        want: Option<T>,
        draw: impl FnOnce(&T) -> Option<(Rect, Vec<u32>)>,
    ) -> Result<(), String> {
        if want == self.shows {
            return Ok(());
        }
        // Kept first: a picture that cannot be shown is tried again when it changes, not ten times a second.
        self.shows = want;
        if let Some(what) = &self.shows {
            if self.overlay.is_none() {
                self.overlay = Some(Overlay::new().map_err(|e| e.to_string())?);
            }
            if let (Some(overlay), Some((at, pixels))) = (&self.overlay, draw(what)) {
                overlay.show(at, &pixels).map_err(|e| e.to_string())?;
            }
        } else if let Some(overlay) = &self.overlay {
            overlay.hide();
        }
        Ok(())
    }
}

/// Draws what the switches ask for the life of this process: the settings are read once a second, so
/// `motus grid show` from a console takes effect here without a restart. A file that does not
/// parse changes nothing.
pub fn follow(
    config: PathBuf,
    first: Switches,
    desktop: Arc<Desktop>,
    lines: crate::Lines,
    stop: crate::Stop,
) {
    let told = Arc::clone(&lines);
    let started = std::thread::Builder::new()
        .name("motus-sight".into())
        .spawn(move || {
            let mut want = first;
            let mut stamp = None;
            let mut read_at = Instant::now();
            let mut grid: Drawn<(Rect, Option<(u32, u32)>)> = Drawn::none();
            let mut target: Drawn<Rect> = Drawn::none();
            let mut found: Drawn<Vec<Named>> = Drawn::none();
            let mut failed = false;
            while !stop.is_stopped() {
                let marks = desktop.marks();
                marks.on.store(want.grid || want.targets, Ordering::Release);
                let part = marks.now();
                let over = want.grid.then(front).flatten().map(|window| {
                    let cell = part
                        .and_then(|part| middle_in(window, part))
                        .and_then(|(x, y)| {
                            let (width, height) = size(window)?;
                            Grid::of(width, height)?.cell_at((x, y), (width, height))
                        });
                    (window, cell)
                });
                let done = grid
                    .show(over, |(window, lit)| {
                        let (width, height) = size(*window)?;
                        let pixels = Grid::of(width, height)?.overlay((width, height), *lit);
                        Some((*window, pixels))
                    })
                    .and_then(|()| {
                        target.show(part.filter(|_| want.targets), |part| {
                            let at = win32::overlay::around(*part);
                            Some((at, win32::overlay::outline(at.width, at.height, INK)))
                        })
                    })
                    .and_then(|()| {
                        found.show(marks.found_now().filter(|_| want.targets), |parts| {
                            found_picture(parts)
                        })
                    });
                if let Err(why) = done
                    && !std::mem::replace(&mut failed, true)
                {
                    told(&format!("the grid and the targets are not shown: {why}"));
                }
                Overlay::pump();
                std::thread::sleep(if want == Switches::default() {
                    SETTINGS
                } else {
                    FOLLOW
                });
                if read_at.elapsed() < SETTINGS {
                    continue;
                }
                read_at = Instant::now();
                let now = std::fs::metadata(&config).and_then(|m| m.modified()).ok();
                if now == stamp {
                    continue;
                }
                stamp = now;
                if let Some(c) = std::fs::read_to_string(&config)
                    .ok()
                    .and_then(|text| crate::config::Config::parse(&text).ok())
                {
                    want = c.indicator.switches();
                }
            }
        });
    if let Err(e) = started {
        lines(&format!("the grid and the targets are not shown: {e}"));
    }
}

fn size(window: Rect) -> Option<(u32, u32)> {
    Some((
        u32::try_from(window.width).ok()?,
        u32::try_from(window.height).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect {
        x: -100,
        y: 50,
        width: 400,
        height: 300,
    };

    #[test]
    fn a_component_is_placed_in_the_window_by_its_middle() {
        let part = |x, y| Rect {
            x,
            y,
            width: 20,
            height: 10,
        };
        assert_eq!(middle_in(WINDOW, part(-100, 50)), Some((10, 5)));
        assert_eq!(middle_in(WINDOW, part(289, 344)), Some((399, 299)));
        assert_eq!(middle_in(WINDOW, part(290, 344)), None, "one past it");
        assert_eq!(middle_in(WINDOW, part(-111, 50)), None, "left of it");
        assert_eq!(middle_in(WINDOW, part(i32::MAX, 0)), None);
    }

    #[test]
    fn everything_found_is_in_one_picture_with_its_name() {
        let part = |x, y| Rect {
            x,
            y,
            width: 30,
            height: 30,
        };
        assert!(found_picture(&[]).is_none());
        let parts = [
            (part(-50, 10), "1 FIRST".to_owned()),
            (part(-50, 90), "2 SECOND".to_owned()),
        ];
        let (at, pixels) = found_picture(&parts).expect("a picture");
        assert_eq!((at.x, at.y), (-54, 6));
        assert_eq!(pixels.len(), (at.width * at.height) as usize);
        let ink = |x: i32, y: i32| pixels[(y * at.width + x) as usize];
        assert_eq!(ink(0, 0), 0xFFFF_8C00, "the first outline");
        assert_eq!(ink(0, 80), 0xFFFF_8C00, "the second");
        assert_eq!(ink(19, 19), 0, "clear inside");
        assert_ne!(ink(40, 2), 0, "a name beside it");
        assert_eq!(ink(19, 60), 0, "nothing between them");
    }

    #[test]
    fn a_mark_goes_soon_after_its_act() {
        let marks = Marks::default();
        marks.after();
        assert_eq!(marks.now(), None);
        marks.set(Some(Mark {
            part: WINDOW,
            until: Instant::now() + MARK_MOST,
        }));
        assert_eq!(marks.now(), Some(WINDOW));
        marks.after();
        let until = marks.mark.lock().expect("mark").expect("a mark").until;
        assert!(until <= Instant::now() + LINGER);
    }
}

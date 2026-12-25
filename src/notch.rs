//! Auto notch: finds the notch app's pill (Fenn) in its own window and keeps the cut-out in step with it. Same logic as the Fenn
//! plugin. Pill: once it has kept its height for a moment, top and bottom stay and only the width follows. Menu: the moment the
//! shape grows downwards the cut-out goes, and with the mouse near it the light goes too. It counts as open until a small, steady
//! pill is seen again; a page of the menu that is hard to read doesn't bring the light back.

const TALL: f32 = 100.0;

/// left, top, right, bottom in the display's pixels
pub type Rect = [f32; 4];

/// One look at the window: `known` is false when something is drawn but its outline can't be told.
#[derive(Clone, Copy)]
pub struct Look {
    pub rect: Rect,
    pub radius: f32,
    pub known: bool,
}

pub struct Tracker {
    pill: Option<Rect>,
    pill_time: f64,
    radius: f32,
    jump_since: Option<f64>,
    rows: i32,
    polled: f64,
    still: Option<(f32, f32, f64)>,
    lock: Option<(f32, f32, f32)>,
    lock_seen: f64,
    menu: bool,
    menu_seen: f64,
    small: Option<(Rect, f64)>,
    menu_bottom: f32,
    near: f64,
    resume: f64,
}

pub struct Cut {
    /// Before the little inset; None for no cut-out.
    pub rect: Option<Rect>,
    pub radius: f32,
    pub attached: bool,
    /// A menu is open and the mouse is near the light: hide it at once.
    pub hide: bool,
}

fn apart(a: &Rect, b: &Rect) -> f32 {
    (0..4).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker {
            pill: None,
            pill_time: -9.0,
            radius: 14.0,
            jump_since: None,
            rows: 260,
            polled: -9.0,
            still: None,
            lock: None,
            lock_seen: -9.0,
            menu: false,
            menu_seen: -9.0,
            small: None,
            menu_bottom: 0.0,
            near: -9.0,
            resume: -9.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Tracker::new();
    }

    /// (shape, radius, tall)
    fn read(&mut self, measure: &mut dyn FnMut(i32) -> Option<Look>) -> (Option<Rect>, f32, bool) {
        let mut tried = Vec::with_capacity(4);
        for rows in [self.rows, 260, 120, 64] {
            if tried.contains(&rows) {
                continue;
            }
            tried.push(rows);
            let Some(l) = measure(rows) else { continue };
            let (t, b) = (l.rect[1], l.rect[3]);
            let cut = b >= rows as f32 - 3.0; // goes on below what was looked at
            if cut {
                self.rows = (self.rows.max(rows) * 2).min(640);
            } else if b < rows as f32 / 3.0 && self.rows > 260 {
                self.rows = (self.rows / 2).max(260);
            }
            let tall = cut || b - t > TALL;
            return (if tall || l.known { Some(l.rect) } else { None }, l.radius, tall);
        }
        (None, 14.0, false)
    }

    fn look(&mut self, now: f64, measure: &mut dyn FnMut(i32) -> Option<Look>) {
        self.polled = now;
        let (seen, radius, tall) = self.read(measure);
        if self.menu {
            match seen {
                Some(s) if !tall => match self.small {
                    Some((r, since)) if apart(&s, &r) <= 4.0 => {
                        if now - since >= 0.12 {
                            self.menu = false;
                            self.menu_bottom = 0.0;
                            self.small = None;
                            self.resume = now + 0.5;
                            self.lock_seen = now;
                        }
                    }
                    _ => self.small = Some((s, now)),
                },
                _ => {
                    self.small = None;
                    if let Some(s) = seen {
                        self.menu_seen = now;
                        self.menu_bottom = self.menu_bottom.max(s[3]);
                    } else if now - self.menu_seen > 4.0 {
                        self.menu = false; // the app is gone or can't be read
                        self.menu_bottom = 0.0;
                        self.resume = now;
                    }
                }
            }
        } else if let Some(s) = seen {
            let grows = self.lock.map(|l| s[3] > l.1 + 14.0 && s[3] > 46.0).unwrap_or(false);
            if tall || grows {
                self.menu = true;
                self.menu_seen = now;
                self.small = None;
                self.menu_bottom = self.menu_bottom.max(s[3]);
                self.pill = None;
                self.jump_since = None;
            }
        }
        if self.menu {
            return;
        }
        match seen {
            Some(s) if !tall => {
                let jump = match self.pill {
                    Some(p) if now - self.pill_time < 0.3 => apart(&s, &p),
                    _ => 0.0,
                };
                if jump > 60.0 && self.jump_since.map(|t| now - t < 0.1).unwrap_or(true) {
                    self.jump_since.get_or_insert(now); // maybe a half-drawn frame: wait a moment
                    self.pill_time = now;
                } else {
                    self.jump_since = None;
                    self.pill = Some(s);
                    self.pill_time = now;
                    self.radius = radius;
                }
            }
            _ => {
                if now - self.pill_time > 0.6 {
                    self.pill = None;
                }
            }
        }
    }

    /// `mouse`: its distance from the top of this display, or None when it is on another one.
    pub fn update(&mut self, now: f64, mouse: Option<f32>, measure: &mut dyn FnMut(i32) -> Option<Look>) -> Cut {
        // with a menu open, look gently: every look makes the app draw again
        if !self.menu || now - self.polled >= 0.05 {
            self.look(now, measure);
        }
        if self.menu {
            if mouse.map(|y| y >= 0.0 && y < (self.menu_bottom + 40.0).max(260.0)).unwrap_or(false) {
                self.near = now;
            }
            return Cut { rect: None, radius: self.radius, attached: false, hide: now - self.near < 0.6 };
        }
        let mut cut = None;
        if let Some(p) = self.pill {
            if self.still.map(|s| (p[1] - s.0).abs() > 2.0 || (p[3] - s.1).abs() > 2.0).unwrap_or(true) {
                self.still = Some((p[1], p[3], now));
            }
            let differs = self.lock.map(|l| (p[1] - l.0).abs() > 3.0 || (p[3] - l.1).abs() > 4.0).unwrap_or(true);
            if differs && now - self.still.unwrap().2 >= 0.2 {
                self.lock = Some((p[1], p[3], self.radius));
            }
            if let Some(l) = self.lock {
                if (p[1] - l.0).abs() <= 8.0 && (p[3] - l.1).abs() <= 14.0 {
                    cut = Some([p[0], l.0, p[2], l.1]);
                    self.lock_seen = now;
                }
            }
        }
        if cut.is_none() && now - self.lock_seen > 1.5 {
            self.lock = None;
            if self.pill.is_none() {
                self.still = None;
            }
        }
        // after the menu closes the light comes back together with its cut-out, not before it
        let hide = cut.is_none() && now < self.resume && now - self.near < 1.2;
        Cut { rect: cut, radius: self.lock.map(|l| l.2).unwrap_or(self.radius), attached: cut.map(|c| c[1] <= 1.0).unwrap_or(false), hide }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What nico's recordings show: a pill, its menu opening, a page that can't be read, the settings panel, closing, a new lyric.
    fn shape(t: f64) -> Option<Look> {
        let k = |v| Some(v);
        let grow = |g: f32, h: f32| k(Look { rect: [407.0 - 150.0 * g, 0.0, 693.0 + 150.0 * g, 36.0 + h * g], radius: 14.0, known: true });
        match t {
            t if t < 2.0 => grow(0.0, 0.0),
            t if t < 2.25 => grow(((t - 2.0) * 4.0) as f32, 200.0),
            t if t < 3.0 => grow(1.0, 200.0),
            t if t < 4.0 => None,
            t if t < 5.0 => k(Look { rect: [300.0, 8.0, 520.0, 180.0], radius: 14.0, known: false }),
            t if t < 7.0 => grow(1.0, 384.0),
            t if t < 7.25 => grow(1.0 - ((t - 7.0) * 4.0) as f32, 384.0),
            _ => k(Look { rect: [440.0, 0.0, 660.0, 36.0], radius: 12.0, known: true }),
        }
    }

    #[test]
    fn menu_never_flashes_or_leaves_a_print() {
        let mut tr = Tracker::new();
        for i in 0..1200 {
            let t = i as f64 / 120.0;
            let mouse = Some(if t > 1.9 && t < 7.05 { 20.0 } else { 500.0 });
            let c = tr.update(t, mouse, &mut |rows| {
                shape(t).map(|mut l| {
                    l.rect[3] = l.rect[3].min(rows as f32);
                    l
                })
            });
            if t > 0.3 && t < 2.0 || t > 7.5 {
                assert!(c.rect.is_some() && !c.hide, "wrapped at {t}");
            }
            if t > 2.05 && t < 7.25 {
                assert!(c.rect.is_none() && c.hide, "hidden at {t}");
            }
        }
    }
}

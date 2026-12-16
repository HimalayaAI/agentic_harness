//! First boot (and `hal setup`): pick the plan (individual or organization),
//! dark or light, and an accent colour. A pure state machine plus a drawing
//! function; `hal-tui` feeds it keys and applies `Setup::preview()` as the
//! live theme, so every choice is previewed on the whole screen.

use crate::kit::*;
use crate::profile::{Plan, Profile, parse_invite};
use crate::sprites::{self, Pose};
use crate::term::*;
use crate::theme::{ACCENTS, Shade, Theme};

const R: i32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Plan,
    Join,
    Look,
    Accent,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Esc,
    Backspace,
    Char(char),
    Paste(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    /// Save `profile`; `invite` is the code to redeem at `profile.org_server`.
    Done {
        profile: Profile,
        invite: Option<String>,
    },
    /// Esc on the first step: leave without changing anything.
    Cancel,
}

#[derive(Debug, Clone)]
pub struct Setup {
    pub step: Step,
    pub profile: Profile,
    /// The invite link or server URL being typed.
    pub join: String,
    pub invite: Option<String>,
    pub error: Option<String>,
    /// Re-running `hal setup` (vs first boot): changes the copy only.
    pub rerun: bool,
}

impl Setup {
    /// Start from `current` (the saved profile, or the default at first boot).
    pub fn new(current: Option<Profile>) -> Self {
        let rerun = current.is_some();
        let profile = current.unwrap_or_default();
        Setup {
            step: Step::Plan,
            join: profile.org_server.clone().unwrap_or_default(),
            profile,
            invite: None,
            error: None,
            rerun,
        }
    }

    /// The theme to draw with right now.
    pub fn preview(&self) -> Theme {
        self.profile.theme
    }

    fn accent_idx(&self) -> usize {
        ACCENTS
            .iter()
            .position(|(_, c)| *c == self.profile.theme.accent)
            .unwrap_or(0)
    }

    pub fn key(&mut self, k: Key) -> Outcome {
        self.error = None;
        match self.step {
            Step::Plan => match k {
                Key::Up | Key::Down | Key::Left | Key::Right => {
                    self.profile.plan = match self.profile.plan {
                        Plan::Individual => Plan::Organization,
                        Plan::Organization => Plan::Individual,
                    }
                }
                Key::Char('1') => self.profile.plan = Plan::Individual,
                Key::Char('2') => self.profile.plan = Plan::Organization,
                Key::Enter => {
                    self.step = match self.profile.plan {
                        Plan::Individual => Step::Look,
                        Plan::Organization => Step::Join,
                    }
                }
                Key::Esc => return Outcome::Cancel,
                _ => {}
            },
            Step::Join => match k {
                Key::Char(c) if !c.is_control() => self.join.push(c),
                Key::Paste(s) => self.join.push_str(s.trim()),
                Key::Backspace => {
                    self.join.pop();
                }
                Key::Enter => {
                    let j = self.join.trim();
                    if j.is_empty() {
                        // Join later with `hal login`; keep any remembered server.
                        self.invite = None;
                        self.step = Step::Look;
                    } else if let Some((server, code)) = parse_invite(j) {
                        self.profile.org_server = Some(server);
                        self.invite = code;
                        self.step = Step::Look;
                    } else {
                        self.error = Some(
                            "That isn't an invite link or a server address (https://…)".into(),
                        );
                    }
                }
                Key::Esc => self.step = Step::Plan,
                _ => {}
            },
            Step::Look => match k {
                Key::Up | Key::Down | Key::Left | Key::Right => {
                    self.profile.theme.shade = match self.profile.theme.shade {
                        Shade::Dark => Shade::Light,
                        Shade::Light => Shade::Dark,
                    }
                }
                Key::Char('1') => self.profile.theme.shade = Shade::Dark,
                Key::Char('2') => self.profile.theme.shade = Shade::Light,
                Key::Enter => self.step = Step::Accent,
                Key::Esc => {
                    self.step = match self.profile.plan {
                        Plan::Individual => Step::Plan,
                        Plan::Organization => Step::Join,
                    }
                }
                _ => {}
            },
            Step::Accent => {
                let n = ACCENTS.len();
                let i = self.accent_idx();
                match k {
                    Key::Right | Key::Down => self.profile.theme.accent = ACCENTS[(i + 1) % n].1,
                    Key::Left | Key::Up => self.profile.theme.accent = ACCENTS[(i + n - 1) % n].1,
                    Key::Char(c @ '1'..='6') => {
                        self.profile.theme.accent = ACCENTS[c as usize - '1' as usize].1
                    }
                    Key::Enter => self.step = Step::Ready,
                    Key::Esc => self.step = Step::Look,
                    _ => {}
                }
            }
            Step::Ready => match k {
                Key::Enter => {
                    return Outcome::Done {
                        profile: self.profile.clone(),
                        invite: self.invite.clone(),
                    };
                }
                Key::Esc => self.step = Step::Accent,
                _ => {}
            },
        }
        Outcome::Continue
    }

    fn step_no(&self) -> (usize, usize) {
        let org = self.profile.plan == Plan::Organization;
        let total = if org { 5 } else { 4 };
        let n = match self.step {
            Step::Plan => 1,
            Step::Join => 2,
            Step::Look => 2 + org as usize,
            Step::Accent => 3 + org as usize,
            Step::Ready => total,
        };
        (n, total)
    }

    pub fn draw(&self, f: u32) -> Term {
        let mut t = Term::new(COLS, R);
        let (n, total) = self.step_no();
        let title = if self.rerun {
            "HAL setup"
        } else {
            "Welcome to HAL"
        };
        t.frame(
            1,
            1,
            COLS - 2,
            36,
            BORDER,
            Some(title),
            Some(&format!("step {n} of {total}")),
        );
        let pose = match self.step {
            Step::Plan => Pose::Idle,
            Step::Join => Pose::Keys,
            Step::Look => Pose::Lantern,
            Step::Accent => Pose::Flags,
            Step::Ready => Pose::Summit,
        };
        sprites::draw(&mut t, 4, 3, pose, f);
        match self.step {
            Step::Plan => self.draw_plan(&mut t),
            Step::Join => self.draw_join(&mut t, f),
            Step::Look => self.draw_look(&mut t),
            Step::Accent => self.draw_accent(&mut t),
            Step::Ready => self.draw_ready(&mut t),
        }
        if let Some(e) = &self.error {
            toast(&mut t, 40, 30, 68, Tone::Bad, "Not quite", e);
        }
        let hint = match self.step {
            Step::Join => "type or paste · enter continue · esc back",
            Step::Ready => "enter save and start · esc back",
            Step::Plan => "↑↓ choose · enter continue · esc cancel",
            _ => "↑↓ choose · enter continue · esc back",
        };
        status(
            &mut t,
            37,
            &[("◆ ", TURQ, false), ("setup", FG, false)],
            &format!("{hint} "),
        );
        t
    }

    fn draw_plan(&self, t: &mut Term) {
        t.put(40, 3, "How will you use HAL?", WHITE, None, true);
        t.text(
            40,
            4,
            "You can switch any time with `hal setup`. Each plan keeps its own data.",
            DIM,
        );
        let items = [
            (
                "Just me",
                "Runs on this machine with a local database. No accounts,",
                "no server, no restrictions.",
            ),
            (
                "With my organization",
                "Join your org's HAL server (it runs on your org's machines).",
                "Admins choose roles and what each role can use and see.",
            ),
        ];
        let sel = match self.profile.plan {
            Plan::Individual => 0,
            Plan::Organization => 1,
        };
        option_rows(t, 7, &items, sel);
    }

    fn draw_join(&self, t: &mut Term, f: u32) {
        t.put(40, 3, "Join your organization", WHITE, None, true);
        t.text(40, 5, "Paste the invite link your admin sent you:", FG);
        t.text(42, 6, "https://hal.acme.internal/join/ABCD-EFGH-JKLM", DIM);
        t.text(
            40,
            8,
            "Or just the server's address, to sign in with a one-time code.",
            FG,
        );
        t.text(
            40,
            9,
            "Leave it empty to join later with `hal login <server>`.",
            DIM,
        );
        t.boxed(40, 11, 68, 3, BORDER, None, TURQ, None, DIM, Some(PANEL));
        let shown: String = {
            let c: Vec<char> = self.join.chars().collect();
            let skip = c.len().saturating_sub(62);
            c[skip..].iter().collect()
        };
        let end = t.put(42, 12, &shown, WHITE, None, false);
        if f.is_multiple_of(2) {
            t.put(end, 12, "▌", TURQ, None, false);
        }
        t.text(
            40,
            16,
            "Your role, teams and the features you can see come from the",
            DIM,
        );
        t.text(
            40,
            17,
            "org's server. Nothing leaves your org's network.",
            DIM,
        );
    }

    fn draw_look(&self, t: &mut Term) {
        t.put(40, 3, "Dark or light?", WHITE, None, true);
        t.text(40, 4, "The whole screen previews your choice.", DIM);
        let items = [
            ("Dark", "Navy background, light text.", ""),
            ("Light", "Light background, dark text.", ""),
        ];
        let sel = match self.profile.theme.shade {
            Shade::Dark => 0,
            Shade::Light => 1,
        };
        option_rows(t, 7, &items, sel);
        sample(t, 14);
    }

    fn draw_accent(&self, t: &mut Term) {
        t.put(40, 3, "Pick an accent colour", WHITE, None, true);
        t.text(
            40,
            4,
            "Used for highlights, the logo and the yeti's gear.",
            DIM,
        );
        let sel = self.accent_idx();
        for (i, (name, c)) in ACCENTS.iter().enumerate() {
            let x = 40 + i as i32 * 11;
            if i == sel {
                t.fill(x - 1, 7, 11, 4, mix(NAVY, TURQ, 0.14));
                t.put(x - 1, 10, "▔▔▔▔▔▔▔▔▔▔▔", TURQ, None, false);
            }
            t.put_raw(x, 7, "████████", *c);
            t.put_raw(x, 8, "████████", *c);
            t.put(
                x,
                9,
                name,
                if i == sel { WHITE } else { DIM },
                None,
                i == sel,
            );
        }
        sample(t, 14);
    }

    fn draw_ready(&self, t: &mut Term) {
        t.put(40, 3, "You're set", WHITE, None, true);
        let plan = match self.profile.plan {
            Plan::Individual => "Individual · local database, no restrictions".to_string(),
            Plan::Organization => match (&self.profile.org_server, &self.invite) {
                (Some(s), Some(_)) => format!("Organization · join {s} with your invite"),
                (Some(s), None) => format!("Organization · sign in to {s}"),
                (None, _) => "Organization · join later with `hal login`".to_string(),
            },
        };
        kv(t, 40, 5, "plan", &plan, 9, FG, None);
        kv(
            t,
            40,
            6,
            "theme",
            self.profile.theme.shade.label(),
            9,
            FG,
            None,
        );
        let acc = crate::theme::accent_label(self.profile.theme.accent);
        kv(t, 40, 7, "accent", &acc, 9, TURQ, None);
        t.text(
            40,
            9,
            "Saved to ~/.config/hal/profile.toml. Change it any time:",
            DIM,
        );
        t.text(42, 10, "hal setup", TURQ);
        t.text(42, 11, "hal setup --mode individual", TURQ);
        t.text(
            42,
            12,
            "hal setup --mode organization --invite <link>",
            TURQ,
        );
        sample(t, 15);
    }
}

/// Two-line numbered options in the onboarding style.
fn option_rows(t: &mut Term, y0: i32, items: &[(&str, &str, &str)], sel: usize) {
    for (i, (a, b, c)) in items.iter().enumerate() {
        let y = y0 + i as i32 * 4;
        let on = i == sel;
        if on {
            t.fill(40, y, 68, 3, mix(NAVY, TURQ, 0.14));
        }
        let n = format!("{}. ", i + 1);
        t.segs(
            40,
            y,
            &[
                (if on { "❯ " } else { "  " }, TURQ, true, None),
                (&n, DIM, false, None),
                (a, if on { WHITE } else { FG }, on, None),
            ],
        );
        t.text(45, y + 1, b, DIM);
        if !c.is_empty() {
            t.text(45, y + 2, c, DIM);
        }
    }
}

/// A slice of a real session, so the preview shows text, a tool call, a diff
/// and a badge in the chosen theme.
fn sample(t: &mut Term, y: i32) {
    t.boxed(
        40,
        y,
        68,
        12,
        BORDER,
        Some("preview"),
        TURQ,
        None,
        DIM,
        None,
    );
    t.segs(
        42,
        y + 1,
        &[
            ("› ", TURQ, true, None),
            ("why is the tokenizer test failing?", WHITE, false, None),
        ],
    );
    t.segs(
        42,
        y + 3,
        &[
            ("● ", LEAF_L, false, None),
            ("read_file", FG, true, None),
            ("  tests/test_norm.py", DIM, false, None),
        ],
    );
    t.put(
        44,
        y + 5,
        "- text = unicodedata.normalize(\"NFKC\", s)",
        FG,
        Some(del_bg()),
        false,
    );
    t.put(
        44,
        y + 6,
        "+ text = unicodedata.normalize(\"NFC\", s) ",
        FG,
        Some(add_bg()),
        false,
    );
    t.text(
        42,
        y + 8,
        "NFKC folds the Devanagari nukta forms, so the round-trip fails.",
        FG,
    );
    badge(t, 42, y + 10, "pass", NAVY, LEAF_L);
    t.text(50, y + 10, "3 tests · 0.4s", DIM);
    meter(t, 80, y + 10, 20, 0.35, TURQ, FAINT);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Setup, keys: &[Key]) -> Outcome {
        let mut last = Outcome::Continue;
        for k in keys {
            last = s.key(k.clone());
        }
        last
    }

    #[test]
    fn individual_path() {
        let mut s = Setup::new(None);
        let out = run(
            &mut s,
            &[
                Key::Enter,
                Key::Down,
                Key::Enter,
                Key::Right,
                Key::Right,
                Key::Enter,
                Key::Enter,
            ],
        );
        let Outcome::Done { profile, invite } = out else {
            panic!("{out:?}")
        };
        assert_eq!(profile.plan, Plan::Individual);
        assert_eq!(profile.theme.shade, Shade::Light);
        assert_eq!(profile.theme.accent, ACCENTS[2].1);
        assert_eq!(invite, None);
    }

    #[test]
    fn org_path_with_invite_link() {
        let mut s = Setup::new(None);
        run(&mut s, &[Key::Char('2'), Key::Enter]);
        assert_eq!(s.step, Step::Join);
        run(&mut s, &[Key::Paste("not a link".into()), Key::Enter]);
        assert!(s.error.is_some());
        assert_eq!(s.step, Step::Join);
        s.join.clear();
        let out = run(
            &mut s,
            &[
                Key::Paste("https://hal.acme.internal/join/abcd-efgh".into()),
                Key::Enter,
                Key::Enter,
                Key::Enter,
                Key::Enter,
            ],
        );
        let Outcome::Done { profile, invite } = out else {
            panic!("{out:?}")
        };
        assert_eq!(profile.plan, Plan::Organization);
        assert_eq!(
            profile.org_server.as_deref(),
            Some("https://hal.acme.internal")
        );
        assert_eq!(invite.as_deref(), Some("ABCD-EFGH"));
    }

    #[test]
    fn switching_back_keeps_the_org_connection() {
        let saved = Profile {
            plan: Plan::Organization,
            org_server: Some("https://hal.acme.internal".into()),
            theme: Theme::default(),
        };
        let mut s = Setup::new(Some(saved));
        assert!(s.rerun);
        let out = run(
            &mut s,
            &[
                Key::Char('1'),
                Key::Enter,
                Key::Enter,
                Key::Enter,
                Key::Enter,
            ],
        );
        let Outcome::Done { profile, .. } = out else {
            panic!("{out:?}")
        };
        assert_eq!(profile.plan, Plan::Individual);
        assert_eq!(
            profile.org_server.as_deref(),
            Some("https://hal.acme.internal")
        );
    }

    #[test]
    fn esc_on_first_step_cancels_and_every_step_draws() {
        let mut s = Setup::new(None);
        for step in [
            Step::Plan,
            Step::Join,
            Step::Look,
            Step::Accent,
            Step::Ready,
        ] {
            s.step = step;
            let t = s.draw(0);
            assert!(t.row_text(1).contains("Welcome to HAL"));
        }
        s.step = Step::Plan;
        assert_eq!(s.key(Key::Esc), Outcome::Cancel);
    }
}

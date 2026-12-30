// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Trends and channels: the clips the world watched most this week, with
//! what Claude makes of them, and all a channel has out, as a table for
//! Excel.
//!
//! Each reading costs money at Apify, so it is only ever the person's own
//! press that begins one, and what it may cost stands beside it.

use super::*;
use concat_host::excel::{Cell, Sheet, workbook};
use concat_host::trends::{self, Channel, Clip, Outcome, Study, TrendError, Trends};

/// What is being read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    Week,
    /// Claude looks at the clips of the week.
    Study,
    Channel(String),
    /// The one clip a film is made after is fetched.
    Clip,
}

/// What a reading brought.
#[derive(Clone, Debug)]
pub(crate) enum Brought {
    Week(Outcome<Vec<Clip>>),
    Channel(Outcome<Channel>),
}

/// The page's state.
#[derive(Default)]
pub(super) struct Radar {
    pub open: bool,
    folder: PathBuf,
    pub kept: Trends,
    /// What is kept could not be read, and is not written over: how much
    /// was spent stands in it.
    broken: bool,
    pub has_key: bool,
    /// Typed, and not kept yet.
    pub key: String,
    pub channel: String,
    pub limit: String,
    pub reading: Option<(Reading, Arc<AtomicBool>)>,
}

/// Dollars, as a person writes them.
pub(super) fn dollars(sum: f64) -> String {
    format!("{sum:.2}")
}

/// What went wrong at Apify, in words; nothing when the person stopped it.
fn trend_trouble(error: &TrendError) -> Option<String> {
    match error {
        TrendError::BadKey => Some(t("trends.badKey")),
        TrendError::NoMoney => Some(t("trends.noMoney")),
        TrendError::Nothing(said) if said.is_empty() => Some(t("trends.nothing")),
        TrendError::Nothing(said) => Some(format!("{} {said}", t("trends.nothing"))),
        TrendError::Failed(why) => Some(tf("trends.failed", &[why])),
        TrendError::Cancelled => None,
    }
}

impl Radar {
    pub(super) fn open(dirs: &AppDirs) -> Radar {
        let folder = dirs.data.join("trends");
        let (kept, broken) = match Trends::open(&folder) {
            Ok(kept) => (kept, false),
            Err(error) => {
                log::error!("make: {error}");
                (Trends::default(), true)
            }
        };
        Radar {
            limit: dollars(kept.limit),
            has_key: trends::key(&dirs.config).is_some(),
            folder,
            kept,
            broken,
            ..Radar::default()
        }
    }

    fn save(&self, studio: &mut Studio) -> bool {
        let kept = if self.broken {
            Err("trends.json".to_owned())
        } else {
            self.kept
                .save(&self.folder)
                .map_err(|error| error.to_string())
        };
        match kept {
            Ok(()) => true,
            Err(error) => {
                studio.notify(&tf("scene.fileFailed", &[&error]), true);
                false
            }
        }
    }

    /// Whether `name` is what is being read.
    pub(super) fn reads(&self, name: &str) -> bool {
        matches!(&self.reading, Some((Reading::Channel(held), _)) if held == name)
    }
}

impl MakePane {
    pub(super) fn press_radar(&mut self, act: MakeAct, at: usize, studio: &mut Studio) {
        match act {
            MakeAct::TrendsOpen => self.radar.open = true,
            MakeAct::TrendsClose => self.radar.open = false,
            MakeAct::TrendsFind => self.find_week(studio),
            MakeAct::TrendsStop => {
                if let Some((_, cancel)) = &self.radar.reading {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            MakeAct::TrendsShow => {
                if let Some(clip) = self.radar.kept.top.get(at)
                    && let Err(error) = crate::platform::open_link(&clip.link)
                {
                    studio.notify(&error, true);
                }
            }
            MakeAct::TrendsStudy => self.study(studio),
            MakeAct::TrendsRepeat => self.repeat(at, studio),
            MakeAct::TrendsTable => {
                let kept = &self.radar.kept;
                let sheets = [
                    clips_sheet(&t("trends.week"), &kept.top, true),
                    study_sheet(&kept.study),
                ];
                save_book(&t("trends.week"), &sheets, studio);
            }
            MakeAct::ChannelAdd => {
                let Some(name) = trends::channel_name(&self.radar.channel) else {
                    studio.notify(&t("trends.badName"), true);
                    return;
                };
                if self.read_channel(name, studio) {
                    self.radar.channel.clear();
                }
            }
            MakeAct::ChannelRead => {
                let channel = self.radar.kept.channels.get(at);
                if let Some(name) = channel.map(|channel| channel.name.clone()) {
                    self.read_channel(name, studio);
                }
            }
            MakeAct::ChannelTable => {
                if let Some(channel) = self.radar.kept.channels.get(at) {
                    save_channel(channel, studio);
                }
            }
            MakeAct::ChannelRemove => {
                let channels = &mut self.radar.kept.channels;
                if at < channels.len() {
                    channels.remove(at);
                    self.radar.save(studio);
                }
            }
            MakeAct::KeepTrendsKey => {
                let key = std::mem::take(&mut self.radar.key);
                match trends::keep_key(&self.config, &key) {
                    Ok(()) => self.radar.has_key = trends::key(&self.config).is_some(),
                    Err(error) => studio.notify(&tf("scene.fileFailed", &[&error]), true),
                }
            }
            MakeAct::ChangeTrendsKey => self.radar.has_key = false,
            _ => {}
        }
    }

    pub(super) fn radar_edited(&mut self, field: MakeField, text: String, studio: &mut Studio) {
        match field {
            MakeField::Channel => self.radar.channel = text,
            MakeField::TrendsKey => self.radar.key = text,
            MakeField::TrendsLimit => {
                // What is no number yet leaves the limit as it was.
                let limit = text.trim().replace(',', ".").parse::<f64>();
                if let Ok(limit) = limit
                    && limit.is_finite()
                    && limit >= 0.0
                {
                    self.radar.kept.limit = limit;
                    self.radar.save(studio);
                }
                self.radar.limit = text;
            }
            _ => {}
        }
    }

    pub(super) fn radar_chose(&mut self, pick: MakePick, at: usize, studio: &mut Studio) {
        if pick == MakePick::ChannelShares {
            self.radar.kept.shares = at == 0;
            self.radar.save(studio);
        }
    }

    /// The key and leave to spend `cost`, which is counted from here on; or
    /// a word on what is missing.
    fn may_spend(&mut self, cost: f64, studio: &mut Studio) -> Option<String> {
        if self.radar.reading.is_some() {
            return None;
        }
        let Some(key) = trends::key(&self.config) else {
            self.radar.has_key = false;
            studio.notify(&t("trends.noKey"), true);
            return None;
        };
        if !self.radar.kept.reserve(cost) {
            let left = dollars(self.radar.kept.left());
            studio.notify(&tf("trends.limitReached", &[&left]), true);
            return None;
        }
        // Not written down it is not spent.
        if !self.radar.save(studio) {
            self.radar.kept.settle(cost, 0.0);
            return None;
        }
        Some(key)
    }

    fn find_week(&mut self, studio: &mut Studio) {
        let cost = Trends::find_cost();
        let Some(key) = self.may_spend(cost, studio) else {
            return;
        };
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Week, Arc::clone(&cancel)));
        let folder = self.radar.folder.join("covers");
        if !start(move || {
            let out = trends::find(&key, &folder, &cancel);
            tell(MakeMsg::TrendsRead(cost, Brought::Week(out)));
        }) {
            self.over(cost, 0.0, studio);
        }
    }

    /// Has Claude say why the clips of the week do well. It is asked at the
    /// person's own Claude account and costs nothing at Apify.
    fn study(&mut self, studio: &mut Studio) {
        if self.radar.reading.is_some() || self.radar.kept.top.is_empty() {
            return;
        }
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Study, Arc::clone(&cancel)));
        let mut clips = self.radar.kept.top.clone();
        let language = language();
        if !start(move || {
            let found = eyes::study(&mut clips, &language, &cancel).map(|study| (clips, study));
            tell(MakeMsg::TrendsStudied(found));
        }) {
            self.radar.reading = None;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    pub(super) fn trends_studied(
        &mut self,
        found: Result<(Vec<Clip>, Study), EyesError>,
        studio: &mut Studio,
    ) {
        self.radar.reading = None;
        match found {
            Ok((clips, study)) => {
                self.radar.kept.top = clips;
                self.radar.kept.study = study;
                self.radar.save(studio);
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    studio.notify(&said, true);
                }
            }
        }
    }

    /// Reads all clips of a channel, for its table; false when that does not
    /// begin.
    fn read_channel(&mut self, name: String, studio: &mut Studio) -> bool {
        let cost = self.radar.kept.channel_cost();
        let Some(key) = self.may_spend(cost, studio) else {
            return false;
        };
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Channel(name.clone()), Arc::clone(&cancel)));
        let shares = self.radar.kept.shares;
        let begun = start(move || {
            let out = trends::channel(&key, &name, shares, cost, &cancel);
            tell(MakeMsg::TrendsRead(cost, Brought::Channel(out)));
        });
        if !begun {
            self.over(cost, 0.0, studio);
        }
        begun
    }

    fn over(&mut self, reserved: f64, cost: f64, studio: &mut Studio) {
        self.radar.reading = None;
        self.radar.kept.settle(reserved, cost);
        self.radar.save(studio);
    }

    pub(super) fn trends_read(&mut self, reserved: f64, brought: Brought, studio: &mut Studio) {
        let week = matches!(brought, Brought::Week(_));
        let (cost, trouble) = match brought {
            Brought::Week(out) => (out.cost, out.found.map(|clips| self.week(clips)).err()),
            Brought::Channel(out) => {
                let trouble = match out.found {
                    Ok(channel) => {
                        self.keep_channel(channel, out.whole, studio);
                        None
                    }
                    Err(error) => Some(error),
                };
                (out.cost, trouble)
            }
        };
        self.over(reserved, cost, studio);
        match trouble {
            // The clips by themselves are half of it.
            None if week => self.study(studio),
            None => {}
            Some(error) => {
                if error == TrendError::BadKey {
                    self.radar.has_key = false;
                }
                if let Some(said) = trend_trouble(&error) {
                    studio.notify(&said, true);
                }
            }
        }
    }

    /// These are the clips of the week now.
    fn week(&mut self, clips: Vec<Clip>) {
        let covers = self.radar.folder.join("covers");
        let before = std::mem::replace(&mut self.radar.kept.top, clips);
        self.radar.kept.found = trends::today();
        self.radar.kept.study = Study::default();
        // The covers of the last list are ours to throw away.
        for clip in before {
            self.thumbs.borrow_mut().remove(&clip.picture);
            if clip.picture.starts_with(&covers)
                && let Err(error) = std::fs::remove_file(&clip.picture)
            {
                log::warn!("make: {}: {error}", clip.picture.display());
            }
        }
    }

    /// Keeps what was read of a channel, and writes its table.
    fn keep_channel(&mut self, channel: Channel, whole: bool, studio: &mut Studio) {
        save_channel(&channel, studio);
        let name = channel.name.clone();
        let count = channel.clips.len();
        let sent = channel
            .clips
            .iter()
            .filter(|clip| clip.shares.is_some())
            .count();
        let channels = &mut self.radar.kept.channels;
        channels.retain(|held| held.name != name);
        channels.insert(0, channel);
        let said = tf("trends.channelRead", &[&name, &count, &sent]);
        if whole {
            studio.notify(&said, false);
        } else {
            studio.notify(&format!("{said} {}", t("trends.notWhole")), true);
        }
    }

    /// Begins a film after a clip: it is fetched, and Claude is shown it with
    /// what makes it do well.
    fn repeat(&mut self, at: usize, studio: &mut Studio) {
        if self.radar.reading.is_some() {
            return;
        }
        let Some(clip) = self.radar.kept.top.get(at).cloned() else {
            return;
        };
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Clip, Arc::clone(&cancel)));
        let folder = self.radar.folder.join("shown");
        if !start(move || {
            let (pictures, seen) = trends::shown(&clip, &folder, &cancel);
            let ask = (!cancel.load(Ordering::Relaxed)).then(|| repeat_ask(&clip, seen));
            tell(MakeMsg::TrendsShown(ask, pictures));
        }) {
            self.radar.reading = None;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    /// The clip is here: with `ask` the chat about the film begins, without
    /// it the person stopped it.
    pub(super) fn trends_shown(&mut self, ask: Option<String>, pictures: Vec<PathBuf>) {
        self.radar.reading = None;
        let Some(ask) = ask else {
            return;
        };
        self.radar.open = false;
        on_ui(move |studio, _, _| {
            studio.handle(Msg::Start(crate::panes::start::StartMsg::Film(
                ask, pictures,
            )));
        });
    }
}

/// What Claude is told to begin a film after `clip`, which it is shown whole
/// or, unless `seen`, by its cover.
fn repeat_ask(clip: &Clip, seen: bool) -> String {
    let caption: String = clip.caption.chars().take(600).collect();
    let why = match clip.why.trim() {
        "" => "–",
        why => why,
    };
    tf(
        "trends.repeatAsk",
        &[
            &clip.owner,
            &clip.views.map(grouped).unwrap_or_else(|| "–".to_owned()),
            &format!("{:.0}", clip.seconds),
            &why,
            &caption.replace(['«', '»'], "\""),
            &t(if seen {
                "trends.framesShown"
            } else {
                "trends.coverShown"
            }),
        ],
    )
}

/// `number` with its thousands apart.
pub(super) fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    out
}

/// How many of a hundred that saw the clip did something with it.
fn answered(clip: &Clip) -> Option<f64> {
    let views = clip.views.filter(|views| *views > 0)?;
    let did = clip.likes? + clip.comments.unwrap_or(0) + clip.shares.unwrap_or(0);
    Some(did as f64 / views as f64 * 100.0)
}

fn clips_sheet(name: &str, clips: &[Clip], owners: bool) -> Sheet {
    let count = |number: Option<u64>| number.map_or(Cell::Empty, Cell::Count);
    let mut columns = vec![
        (t("make.colDay"), 12),
        (t("make.colCaption"), 60),
        (t("make.colViews"), 14),
        (t("make.colLikes"), 12),
        (t("make.colComments"), 15),
        (t("make.colShares"), 12),
        (t("trends.colAnswered"), 14),
        (t("trends.colSeconds"), 12),
        (t("make.colLink"), 44),
    ];
    // The place in the list, from the clip seen most.
    columns.insert(0, (t("trends.colPlace"), 7));
    if owners {
        columns.insert(2, (t("trends.channel"), 24));
        columns.push((t("trends.colWhy"), 70));
    } else {
        columns.push((t("trends.colFollowers"), 16));
    }
    let rows = clips
        .iter()
        .enumerate()
        .map(|(at, clip)| {
            let mut row = vec![
                Cell::Count(at as u64 + 1),
                Cell::Day(clip.day.clone()),
                Cell::Text(clip.caption.replace(['\r', '\n'], " ")),
                count(clip.views),
                count(clip.likes),
                count(clip.comments),
                count(clip.shares),
                answered(clip).map_or(Cell::Empty, Cell::Number),
                Cell::Number(clip.seconds),
                Cell::Link(clip.link.clone()),
            ];
            if owners {
                row.insert(2, Cell::Text(clip.owner.clone()));
                row.push(Cell::Text(clip.why.clone()));
            } else {
                row.push(count(clip.followers));
            }
            row
        })
        .collect();
    Sheet {
        name: name.to_owned(),
        columns,
        rows,
    }
}

/// What Claude said of the week.
fn study_sheet(study: &Study) -> Sheet {
    let row = |what: String, said: &String| vec![Cell::Text(what), Cell::Text(said.clone())];
    let mut rows = vec![row(t("trends.summary"), &study.summary)];
    rows.extend(study.works.iter().map(|said| row(t("trends.works"), said)));
    rows.extend(study.ideas.iter().map(|said| row(t("trends.ideas"), said)));
    Sheet {
        name: t("trends.study"),
        columns: vec![(t("trends.study"), 30), (String::new(), 140)],
        rows,
    }
}

/// The channels in a line each.
fn overview(channels: &[&Channel]) -> Sheet {
    let rows = channels
        .iter()
        .map(|channel| {
            let views: Vec<u64> = channel.clips.iter().filter_map(|clip| clip.views).collect();
            let sum: u64 = views.iter().sum();
            let shares: Vec<u64> = channel
                .clips
                .iter()
                .filter_map(|clip| clip.shares)
                .collect();
            let per = |sum: u64, of: usize| match of {
                0 => Cell::Empty,
                of => Cell::Count(sum / of as u64),
            };
            vec![
                Cell::Text(channel.name.clone()),
                Cell::Day(channel.read.clone()),
                channel.followers.map_or(Cell::Empty, Cell::Count),
                Cell::Count(channel.clips.len() as u64),
                Cell::Count(sum),
                per(sum, views.len()),
                views
                    .iter()
                    .max()
                    .map_or(Cell::Empty, |most| Cell::Count(*most)),
                per(shares.iter().sum(), shares.len()),
            ]
        })
        .collect();
    Sheet {
        name: t("trends.overview"),
        columns: vec![
            (t("trends.channel"), 28),
            (t("trends.colRead"), 14),
            (t("trends.colFollowers"), 16),
            (t("trends.colClips"), 12),
            (t("make.colViews"), 16),
            (t("trends.colAverage"), 22),
            (t("trends.colBest"), 20),
            (t("trends.colShares"), 22),
        ],
        rows,
    }
}

fn save_channel(channel: &Channel, studio: &mut Studio) {
    let sheets = [
        clips_sheet(&channel.name, &channel.clips, false),
        overview(&[channel]),
    ];
    save_book(&channel.name, &sheets, studio);
}

/// Writes `sheets` to the desktop as a file of their own, and shows it.
fn save_book(name: &str, sheets: &[Sheet], studio: &mut Studio) {
    let folder = std::env::home_dir().map_or_else(PathBuf::new, |home| home.join("Desktop"));
    let name = format!(
        "{} {}",
        concat_host::projects::folder_name(name),
        trends::today()
    );
    let path = concat_host::dreamina::free_name(&folder, &name, "xlsx");
    let shown = std::fs::write(&path, workbook(sheets))
        .map_err(|error| tf("scene.fileFailed", &[&error]))
        .and_then(|()| crate::platform::reveal(&path.to_string_lossy()));
    if let Err(error) = shown {
        studio.notify(&error, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_stand_apart() {
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234_567), "1\u{a0}234\u{a0}567");
    }

    #[test]
    fn every_row_has_a_cell_for_every_column() {
        let clip = Clip {
            views: Some(200),
            likes: Some(10),
            ..Clip::default()
        };
        for owners in [false, true] {
            let sheet = clips_sheet("a", std::slice::from_ref(&clip), owners);
            assert_eq!(sheet.columns.len(), sheet.rows[0].len());
        }
        assert_eq!(answered(&clip), Some(5.0));
        let channel = Channel {
            clips: vec![clip],
            ..Channel::default()
        };
        let study = study_sheet(&Study::default());
        for sheet in [overview(&[&channel]), study] {
            assert_eq!(sheet.columns.len(), sheet.rows[0].len());
        }
    }
}

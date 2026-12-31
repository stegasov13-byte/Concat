// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Trends and channels: the week's clips that can be made with AI, with what
//! Claude makes of them, and the strongest clips of the channels the person
//! names, as one table for Excel.
//!
//! Each reading costs money at Apify, so it is only ever the person's own
//! press that begins one, and what it may cost stands beside it.

use super::*;
use concat_host::excel::{Cell, Sheet, workbook};
use concat_host::trends::{self, Channel, Clip, Gathered, Outcome, Study, TrendError, Trends};

/// What is being read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    Week,
    /// Claude looks at the clips of the week, or at those of the channels.
    Study,
    /// The channels, this one of them now.
    Channel(String),
    /// The one clip a film is made after is fetched.
    Clip,
}

/// How many of a channel's strongest clips can be asked for, and out of how
/// many days; zero is all.
pub(super) const MOSTS: [usize; 4] = [5, 10, 20, 0];
pub(super) const DAYS: [i64; 3] = [90, 365, 0];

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
    format!("{sum:.2}").replace('.', &t("format.point"))
}

/// What went wrong at Apify, in words; nothing when the person stopped it.
fn trend_trouble(error: &TrendError) -> Option<String> {
    match error {
        TrendError::BadKey => Some(t("trends.badKey")),
        TrendError::NoMoney => Some(t("trends.noMoney")),
        TrendError::Nothing(said) if said.is_empty() => Some(t("trends.nothing")),
        TrendError::Nothing(said) => Some(format!("{} {said}", t("trends.nothing"))),
        TrendError::NoneFit => Some(t("trends.noneFit")),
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
                    clips_sheet(&t("trends.weekly"), &kept.top),
                    study_sheet(&kept.study),
                ];
                save_book(&t("trends.weekly"), &sheets, studio);
            }
            MakeAct::ChannelAdd => {
                self.add_channels(studio);
            }
            MakeAct::ChannelRead => {
                let added = self.add_channels(studio);
                if added {
                    self.gather(studio);
                }
            }
            MakeAct::ChannelTable => save_channels(&self.radar.kept, studio),
            MakeAct::ChannelStudy => self.study_channels(studio),
            MakeAct::ChannelShow => {
                if let Some((_, clip)) = strongest(&self.radar.kept.channels).get(at)
                    && let Err(error) = crate::platform::open_link(&clip.link)
                {
                    studio.notify(&error, true);
                }
            }
            MakeAct::ChannelRemove => {
                let names = &mut self.radar.kept.wish.names;
                if at < names.len() {
                    names.remove(at);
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
        let wish = &mut self.radar.kept.wish;
        match pick {
            MakePick::ChannelShares => wish.sent = at == 1,
            MakePick::ChannelMost => wish.most = MOSTS.get(at).copied().unwrap_or(0),
            MakePick::ChannelDays => wish.days = DAYS.get(at).copied().unwrap_or(0),
            _ => return,
        }
        self.radar.save(studio);
    }

    /// Puts what is typed on the list of channels; false when it is no
    /// channel's name.
    fn add_channels(&mut self, studio: &mut Studio) -> bool {
        if self.radar.channel.trim().is_empty() {
            return true;
        }
        let Some(typed) = trends::channel_names(&self.radar.channel) else {
            studio.notify(&t("trends.badName"), true);
            return false;
        };
        let names = &mut self.radar.kept.wish.names;
        for name in typed {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let whole = names.len() <= trends::MOST_CHANNELS;
        names.truncate(trends::MOST_CHANNELS);
        self.radar.channel.clear();
        if !whole {
            studio.notify(&tf("trends.tooMany", &[&trends::MOST_CHANNELS]), true);
        }
        self.radar.save(studio) && whole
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
        // A place of their own, or a clip found again would lose its cover with
        // the last list.
        let begun = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let folder = self.radar.folder.join("covers");
        let folder = folder.join(begun.as_millis().to_string());
        let language = language();
        if !start(move || {
            let mut out = trends::find(&key, &folder, &cancel);
            out.found = out.found.and_then(|clips| {
                match eyes::choose(&clips, trends::TOP, &language, &cancel) {
                    Ok(fit) => {
                        log::info!("make: {} of {} trends fit", fit.len(), clips.len());
                        let kept = trends::keep(clips, Some(&fit));
                        if kept.is_empty() {
                            Err(TrendError::NoneFit)
                        } else {
                            Ok(kept)
                        }
                    }
                    Err(EyesError::Cancelled) => {
                        trends::keep(clips, Some(&[]));
                        Err(TrendError::Cancelled)
                    }
                    Err(error) => {
                        log::warn!("make: nobody chose among the trends: {error:?}");
                        Ok(trends::keep(clips, None))
                    }
                }
            });
            tell(MakeMsg::TrendsRead(cost, out));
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

    /// Reads the channels on the list and keeps the strongest clips of each.
    fn gather(&mut self, studio: &mut Studio) {
        let wish = self.radar.kept.wish.clone();
        let Some(first) = wish.names.first().cloned() else {
            return;
        };
        let cost = wish.cost();
        let Some(key) = self.may_spend(cost, studio) else {
            return;
        };
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Channel(first), Arc::clone(&cancel)));
        if !start(move || {
            let now = |name: &str| tell(MakeMsg::ChannelNow(name.to_owned()));
            let out = trends::gather(&key, &wish, &cancel, &now);
            tell(MakeMsg::ChannelsRead(cost, out));
        }) {
            self.over(cost, 0.0, studio);
        }
    }

    /// The reading has come to the channel `name`.
    pub(super) fn channel_now(&mut self, name: String) {
        if let Some((reading @ Reading::Channel(_), _)) = &mut self.radar.reading {
            *reading = Reading::Channel(name);
        }
    }

    pub(super) fn channels_read(&mut self, reserved: f64, out: Gathered, studio: &mut Studio) {
        let any = !out.channels.is_empty();
        if any {
            self.radar.kept.channels = out.channels;
            self.radar.kept.channels_study = Study::default();
        }
        self.over(reserved, out.cost, studio);
        let mut said = Vec::new();
        for (name, error) in &out.failed {
            if *error == TrendError::BadKey {
                self.radar.has_key = false;
            }
            if let Some(why) = trend_trouble(error) {
                said.push(tf("trends.notRead", &[name, &why]));
            }
        }
        for name in &out.cut {
            said.push(tf("trends.cut", &[name, &trends::MOST_CLIPS]));
        }
        if !said.is_empty() {
            studio.notify(&said.join("\n"), true);
        }
        if any {
            self.study_channels(studio);
        }
    }

    /// Has Claude say what the strongest clips of the channels have in
    /// common. It costs nothing at Apify.
    fn study_channels(&mut self, studio: &mut Studio) {
        if self.radar.reading.is_some() || self.radar.kept.channels.is_empty() {
            return;
        }
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Study, Arc::clone(&cancel)));
        let channels = self.radar.kept.channels.clone();
        let language = language();
        if !start(move || {
            let found = eyes::channels(&channels, &language, &cancel);
            tell(MakeMsg::ChannelsStudied(found));
        }) {
            self.radar.reading = None;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    pub(super) fn channels_studied(
        &mut self,
        found: Result<Study, EyesError>,
        studio: &mut Studio,
    ) {
        self.radar.reading = None;
        match found {
            Ok(study) => {
                self.radar.kept.channels_study = study;
                self.radar.save(studio);
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    studio.notify(&said, true);
                }
            }
        }
    }

    fn over(&mut self, reserved: f64, cost: f64, studio: &mut Studio) {
        self.radar.reading = None;
        self.radar.kept.settle(reserved, cost);
        self.radar.save(studio);
    }

    pub(super) fn trends_read(
        &mut self,
        reserved: f64,
        out: Outcome<Vec<Clip>>,
        studio: &mut Studio,
    ) {
        let trouble = out.found.map(|clips| self.week(clips)).err();
        self.over(reserved, out.cost, studio);
        match trouble {
            // The clips by themselves are half of it.
            None => self.study(studio),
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
            // Goes only once it is empty.
            if let Some(folder) = clip.picture.parent().filter(|folder| **folder != covers) {
                let _ = std::fs::remove_dir(folder);
            }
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
    let shown = if seen {
        t("trends.framesShown")
    } else {
        t("trends.coverShown")
    };
    tf(
        "trends.repeatAsk",
        &[
            &clip.owner,
            &clip.views.map(grouped).unwrap_or_else(|| "–".to_owned()),
            &format!("{:.0}", clip.seconds),
            &why,
            &caption.replace(['«', '»'], "\""),
            &shown,
        ],
    )
}

/// The clips of all `channels`, those seen most first.
pub(super) fn strongest(channels: &[Channel]) -> Vec<(&Channel, &Clip)> {
    let mut all: Vec<(&Channel, &Clip)> = channels
        .iter()
        .flat_map(|channel| channel.clips.iter().map(move |clip| (channel, clip)))
        .collect();
    all.sort_by_key(|(_, clip)| std::cmp::Reverse(clip.views));
    all
}

/// What a clip is called: the first line of its description, for Instagram
/// has no titles.
pub(super) fn called(clip: &Clip) -> &str {
    clip.caption
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or_else(|| clip.caption.trim())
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

fn clips_sheet(name: &str, clips: &[Clip]) -> Sheet {
    let count = |number: Option<u64>| number.map_or(Cell::Empty, Cell::Count);
    let columns = vec![
        // The place in the list, from the clip seen most.
        (t("trends.colPlace"), 7),
        (t("make.colDay"), 12),
        (t("trends.channel"), 24),
        (t("make.colCaption"), 60),
        (t("make.colViews"), 14),
        (t("make.colLikes"), 12),
        (t("make.colComments"), 15),
        (t("make.colShares"), 12),
        (t("trends.colAnswered"), 14),
        (t("trends.colSeconds"), 12),
        (t("make.colLink"), 44),
        (t("trends.colWhy"), 70),
    ];
    let rows = clips
        .iter()
        .enumerate()
        .map(|(at, clip)| {
            vec![
                Cell::Count(at as u64 + 1),
                Cell::Day(clip.day.clone()),
                Cell::Text(clip.owner.clone()),
                Cell::Text(clip.caption.replace(['\r', '\n'], " ")),
                count(clip.views),
                count(clip.likes),
                count(clip.comments),
                count(clip.shares),
                answered(clip).map_or(Cell::Empty, Cell::Number),
                Cell::Number(clip.seconds),
                Cell::Link(clip.link.clone()),
                Cell::Text(clip.why.clone()),
            ]
        })
        .collect();
    Sheet {
        name: name.to_owned(),
        columns,
        rows,
    }
}

/// The strongest clips of all `channels` in one list.
fn channels_sheet(channels: &[Channel]) -> Sheet {
    let count = |number: Option<u64>| number.map_or(Cell::Empty, Cell::Count);
    let columns = vec![
        (t("trends.colPlace"), 7),
        (t("trends.channel"), 24),
        (t("make.colDay"), 12),
        (t("make.colCaption"), 60),
        (t("make.colViews"), 14),
        (t("trends.colStronger"), 20),
        (t("make.colLikes"), 12),
        (t("make.colComments"), 15),
        (t("make.colShares"), 12),
        (t("trends.colAnswered"), 14),
        (t("trends.colSeconds"), 12),
        (t("trends.colFollowers"), 16),
        (t("make.colLink"), 44),
    ];
    let rows = strongest(channels)
        .iter()
        .enumerate()
        .map(|(at, (channel, clip))| {
            vec![
                Cell::Count(at as u64 + 1),
                Cell::Text(channel.name.clone()),
                Cell::Day(clip.day.clone()),
                Cell::Text(clip.caption.replace(['\r', '\n'], " ")),
                count(clip.views),
                channel.stronger(clip).map_or(Cell::Empty, Cell::Number),
                count(clip.likes),
                count(clip.comments),
                count(clip.shares),
                answered(clip).map_or(Cell::Empty, Cell::Number),
                Cell::Number(clip.seconds),
                count(channel.followers),
                Cell::Link(clip.link.clone()),
            ]
        })
        .collect();
    Sheet {
        name: t("trends.strongest"),
        columns,
        rows,
    }
}

/// What Claude said of them.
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
fn overview(channels: &[Channel]) -> Sheet {
    let rows = channels
        .iter()
        .map(|channel| {
            let best = channel.clips.iter().filter_map(|clip| clip.views).max();
            vec![
                Cell::Text(channel.name.clone()),
                Cell::Day(channel.read.clone()),
                channel.followers.map_or(Cell::Empty, Cell::Count),
                Cell::Count(channel.looked.max(channel.clips.len()) as u64),
                match channel.average {
                    0 => Cell::Empty,
                    average => Cell::Count(average),
                },
                best.map_or(Cell::Empty, Cell::Count),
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
            (t("trends.colAverage"), 22),
            (t("trends.colBest"), 20),
        ],
        rows,
    }
}

/// The one book of all channels.
fn save_channels(kept: &Trends, studio: &mut Studio) {
    let mut sheets = vec![channels_sheet(&kept.channels), overview(&kept.channels)];
    if !kept.channels_study.summary.is_empty() {
        sheets.push(study_sheet(&kept.channels_study));
    }
    let name = match kept.channels.as_slice() {
        [channel] => channel.name.clone(),
        _ => t("trends.strongest"),
    };
    save_book(&name, &sheets, studio);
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
        assert_eq!(answered(&clip), Some(5.0));
        let week = clips_sheet("a", std::slice::from_ref(&clip));
        let channels = [Channel {
            clips: vec![clip],
            ..Channel::default()
        }];
        let study = study_sheet(&Study::default());
        for sheet in [week, channels_sheet(&channels), overview(&channels), study] {
            assert_eq!(sheet.columns.len(), sheet.rows[0].len());
        }
    }

    #[test]
    fn a_clip_is_called_by_its_first_words() {
        let clip = Clip {
            caption: "\n#fyp\n Der Schlüssel \nmehr".to_owned(),
            ..Clip::default()
        };
        assert_eq!(called(&clip), "Der Schlüssel");
    }
}

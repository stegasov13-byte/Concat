// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Trends and channels: the week's clips that can be made with AI, with what
//! Claude makes of them, and the strongest clips of the channels the person
//! names, as one table for Excel.
//!
//! Each reading costs money at Apify, so it is only ever the person's own
//! press that begins one, and what it may cost stands beside it.

use super::*;
use concat_host::breakdown::{self, Breakdown, Stage, Trouble, Word};
use concat_host::excel::{Cell, Sheet, workbook};
use concat_host::trends::{
    self, Channel, Clip, Gathered, Outcome, Study, Theme, TrendError, Trends,
};

/// What is being read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    Week,
    /// Claude looks at the clips of the channels.
    Study,
    /// Claude looks which of the week's clips it would advise.
    Advice,
    /// The channels, this one of them now.
    Channel(String),
    /// The one clip a film is made after is taken apart.
    Clip(Stage),
}

/// How many of a channel's strongest clips can be asked for, and out of how
/// many days; zero is all.
pub(super) const MOSTS: [usize; 4] = [5, 10, 20, 0];
pub(super) const DAYS: [i64; 3] = [90, 365, 0];

/// How many clips are shown at first, and how many more each time: two
/// hundred covers at once would hold the window up.
const PAGE: usize = 40;

/// Which of the clips are shown, in the order they stand on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Shown {
    #[default]
    All,
    Advice,
    Liked,
    Hidden,
    Of(Theme),
}

pub(super) const SHOWN: [Shown; 8] = [
    Shown::All,
    Shown::Advice,
    Shown::Liked,
    Shown::Hidden,
    Shown::Of(Theme::Animation),
    Shown::Of(Theme::Skit),
    Shown::Of(Theme::Ad),
    Shown::Of(Theme::Other),
];

/// A clip that was taken apart, with what came of it.
pub(crate) type Taken = Result<(Clip, Breakdown), Trouble>;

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
    /// The clip that is watched, and whether without its sound.
    pub watched: Option<watch::Watched>,
    /// Its link, when it is one of those on the page.
    watching: String,
    /// Which clips are shown, and how many pages more than the first.
    pub shown: Shown,
    pages: usize,
    muted: bool,
    /// Out of how many days clips are being looked for.
    asked: i64,
    /// The clip that was taken apart, and is looked at.
    pub taken: Option<(Clip, Breakdown)>,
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

    /// The clips of the choice that is shown, all of them.
    pub(super) fn view(&self) -> Vec<&Clip> {
        let kept = &self.kept;
        match self.shown {
            Shown::All => kept.top.iter().collect(),
            Shown::Advice => {
                let advice = kept.advice.iter().flatten();
                advice
                    .filter_map(|code| kept.top.iter().find(|clip| clip.code() == code))
                    .collect()
            }
            Shown::Liked => kept.liked.iter().collect(),
            Shown::Hidden => kept.hidden.iter().collect(),
            Shown::Of(theme) => {
                let top = kept.top.iter();
                top.filter(|clip| Theme::of(clip) == theme).collect()
            }
        }
    }

    /// How many of them are on the page.
    pub(super) fn on_page(&self) -> usize {
        PAGE * (1 + self.pages)
    }

    /// How many clips there are of each choice, those hidden not counted;
    /// nothing for the advice nobody asked for.
    pub(super) fn counts(&self) -> [Option<usize>; 8] {
        let kept = &self.kept;
        let hidden: std::collections::HashSet<&str> = kept.hidden.iter().map(Clip::code).collect();
        let left: Vec<&Clip> = kept
            .top
            .iter()
            .filter(|clip| !hidden.contains(clip.code()))
            .collect();
        let themes: Vec<Theme> = left.iter().map(|clip| Theme::of(clip)).collect();
        SHOWN.map(|shown| match shown {
            Shown::All => Some(left.len()),
            Shown::Advice => kept.advice.as_ref().map(|codes| {
                let codes = codes.iter();
                codes.filter(|code| !hidden.contains(code.as_str())).count()
            }),
            Shown::Liked => Some(kept.liked.len()),
            Shown::Hidden => Some(kept.hidden.len()),
            Shown::Of(theme) => Some(themes.iter().filter(|held| **held == theme).count()),
        })
    }

    /// Throws the cover of `clip` away once nothing shows it.
    fn drop_cover(&self, clip: &Clip) {
        let covers = self.folder.join("covers");
        if clip.picture.starts_with(&covers) && !self.kept.shows(&clip.picture) {
            if let Err(error) = std::fs::remove_file(&clip.picture) {
                log::warn!("make: {}: {error}", clip.picture.display());
            }
            // Goes only once it is empty.
            if let Some(folder) = clip.picture.parent().filter(|folder| **folder != covers) {
                let _ = std::fs::remove_dir(folder);
            }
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
            MakeAct::TrendsShow => self.watch(at, studio),
            MakeAct::TrendsLike => self.mark(at, true, studio),
            MakeAct::TrendsHide => self.mark(at, false, studio),
            MakeAct::TrendsMore => self.radar.pages += 1,
            MakeAct::TrendsAdvise => self.advise(studio),
            MakeAct::WatchClose => self.radar.watched = None,
            MakeAct::WatchToggle => {
                if let Some(watched) = &mut self.radar.watched {
                    watched.toggle();
                }
            }
            MakeAct::WatchMute => {
                if let Some(watched) = &mut self.radar.watched {
                    self.radar.muted = watched.mute();
                }
            }
            MakeAct::WatchSeek => {
                if let Some(watched) = &self.radar.watched {
                    watched.seek(at);
                }
            }
            MakeAct::WatchPage => {
                let watched = self.radar.watched.take();
                let view = self.radar.view();
                if let Some(clip) = watched.and_then(|watched| view.get(watched.at).copied())
                    && let Err(error) = crate::platform::open_link(&clip.link)
                {
                    studio.notify(&error, true);
                }
            }
            MakeAct::TrendsRepeat => {
                if let Some(clip) = self.radar.view().get(at).map(|clip| (*clip).clone()) {
                    self.repeat(clip, studio);
                }
            }
            MakeAct::BreakdownClose => self.radar.taken = None,
            MakeAct::BreakdownSave => {
                if let Some((clip, taken)) = &self.radar.taken {
                    let name = format!("{} {}", t("breakdown.title"), clip.owner);
                    save_book(&name, &breakdown_sheets(taken), studio);
                }
            }
            MakeAct::BreakdownFilm => {
                let Some((clip, taken)) = self.radar.taken.take() else {
                    return;
                };
                self.radar.open = false;
                let ask = film_ask(&clip, &taken);
                let pictures = some_of(&taken);
                let lines = taken.lines.iter().filter(|line| !line.pause).count();
                let brief = Brief {
                    title: tf("breakdown.of", &[&clip.owner]),
                    note: tf(
                        "talk.briefNote",
                        &[&format!("{:.0}", taken.seconds), &taken.shots.len(), &lines],
                    ),
                    picture: clip.picture.clone(),
                };
                on_ui(move |studio, _, _| {
                    studio.handle(Msg::Start(crate::panes::start::StartMsg::Film(
                        ask,
                        pictures,
                        Some(brief),
                    )));
                });
            }
            MakeAct::TrendsTable => {
                let kept = &self.radar.kept;
                let clips: Vec<Clip> = self.radar.view().into_iter().cloned().collect();
                let sheets = [clips_sheet(&trends_title(kept.top_days), &clips)];
                save_book(&trends_title(kept.top_days), &sheets, studio);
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
        if pick == MakePick::TrendsShown {
            self.radar.shown = SHOWN.get(at).copied().unwrap_or_default();
            self.radar.pages = 0;
            return;
        }
        let wish = &mut self.radar.kept.wish;
        match pick {
            MakePick::ChannelShares => wish.sent = at == 1,
            MakePick::ChannelMost => wish.most = MOSTS.get(at).copied().unwrap_or(0),
            MakePick::TrendsDays => {
                self.radar.kept.days = trends::SPANS.get(at).copied().unwrap_or(trends::SPANS[2]);
            }
            MakePick::TrendsLeast => {
                let least = trends::LEASTS.get(at).copied();
                self.radar.kept.least = least.unwrap_or(trends::LEASTS[3]);
            }
            MakePick::TrendsMarked => self.radar.kept.marked = at == 1,
            MakePick::TrendsTop => {
                self.radar.kept.wanted = trends::TOPS.get(at).copied().unwrap_or(trends::TOPS[3]);
            }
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
        let cost = self.radar.kept.find_cost();
        let search = self.radar.kept.search();
        self.radar.asked = search.days;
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
        if !start(move || {
            let out = trends::find(&key, &search, &folder, &cancel);
            tell(MakeMsg::TrendsRead(cost, out));
        }) {
            self.over(cost, 0.0, studio);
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
        let wordless = out.wordless;
        let trouble = out.found.map(|clips| self.week(clips)).err();
        self.over(reserved, out.cost, studio);
        match trouble {
            None if wordless => studio.notify(&t("trends.wordless"), true),
            // What is in them the person sees for themselves.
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
        self.radar.watched = None;
        self.radar.shown = Shown::All;
        self.radar.pages = 0;
        let before = std::mem::replace(&mut self.radar.kept.top, clips);
        self.radar.kept.top_days = self.radar.asked;
        self.radar.kept.found = trends::today();
        self.radar.kept.study = Study::default();
        self.radar.kept.advice = None;
        // What was hidden before does not come again.
        let hidden = self.radar.kept.hidden.clone();
        let (gone, left): (Vec<Clip>, Vec<Clip>) = std::mem::take(&mut self.radar.kept.top)
            .into_iter()
            .partition(|clip| hidden.iter().any(|held| held.same(clip)));
        self.radar.kept.top = left;
        // The covers of the last list are ours to throw away.
        for clip in before.into_iter().chain(gone) {
            if !self.radar.kept.shows(&clip.picture) {
                self.thumbs.borrow_mut().remove(&clip.picture);
            }
            self.radar.drop_cover(&clip);
        }
    }

    /// Plays a clip in the window, or opens its page where that cannot be.
    fn watch(&mut self, at: usize, studio: &mut Studio) {
        let Some(clip) = self.radar.view().get(at).map(|clip| (*clip).clone()) else {
            return;
        };
        // There is always one to go on to, as long as there are any.
        if at + 1 >= self.radar.on_page() {
            self.radar.pages += 1;
        }
        // The one before stops first.
        self.radar.watched = None;
        self.radar.watching.clone_from(&clip.link);
        let cover = if clip.picture.as_os_str().is_empty() {
            slint::Image::default()
        } else {
            self.small(&clip.picture)
        };
        self.radar.watched = watch::Watched::begin(at, &clip.video, cover, self.radar.muted);
        if self.radar.watched.is_none()
            && let Err(error) = crate::platform::open_link(&clip.link)
        {
            studio.notify(&error, true);
        }
    }

    /// Plays what is at `address` in the window, as the trends are played.
    pub(super) fn play(&mut self, address: &str, cover: slint::Image) {
        self.radar.watched = None;
        self.radar.watching.clear();
        self.radar.watched = watch::Watched::begin(0, address, cover, self.radar.muted);
    }

    /// Whether a clip is being watched.
    pub(super) fn plays(&self) -> bool {
        self.radar.watched.is_some()
    }

    /// The person likes the clip at `at`, or hides it, or takes that back.
    fn mark(&mut self, at: usize, liked: bool, studio: &mut Studio) {
        let Some(clip) = self.radar.view().get(at).map(|clip| (*clip).clone()) else {
            return;
        };
        self.radar.kept.mark(&clip, liked);
        self.radar.drop_cover(&clip);
        self.radar.save(studio);
        // It may have left the page, or moved on it.
        if self.radar.watched.is_some() && !self.radar.watching.is_empty() {
            let view = self.radar.view();
            let place = view
                .iter()
                .position(|clip| clip.link == self.radar.watching);
            match (place, &mut self.radar.watched) {
                (Some(place), Some(watched)) => watched.at = place,
                _ => self.radar.watched = None,
            }
        }
    }

    /// Has Claude say which of the clips it would advise. It costs nothing
    /// at Apify, and is only done when the person asks.
    fn advise(&mut self, studio: &mut Studio) {
        if self.radar.reading.is_some() {
            return;
        }
        let kept = &self.radar.kept;
        let clips: Vec<Clip> = kept
            .top
            .iter()
            .filter(|clip| kept.taste(clip) != Some(false))
            .take(eyes::ADVISED)
            .cloned()
            .collect();
        if clips.is_empty() {
            return;
        }
        let (liked, hidden, days) = (kept.liked.clone(), kept.hidden.clone(), kept.top_days);
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Advice, Arc::clone(&cancel)));
        let language = language();
        if !start(move || {
            let found = eyes::advise(&clips, &liked, &hidden, days, &language, &cancel);
            tell(MakeMsg::TrendsAdvised(found.map(|places| {
                let codes = places.iter().filter_map(|place| clips.get(place - 1));
                codes.map(|clip| clip.code().to_owned()).collect()
            })));
        }) {
            self.radar.reading = None;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    pub(super) fn trends_advised(
        &mut self,
        found: Result<Vec<String>, EyesError>,
        studio: &mut Studio,
    ) {
        self.radar.reading = None;
        match found {
            Ok(codes) => {
                self.radar.kept.advice = Some(codes);
                self.radar.save(studio);
            }
            Err(error) => {
                if let Some(said) = eyes_trouble(&error) {
                    studio.notify(&said, true);
                }
            }
        }
    }

    /// Takes a clip apart, for a film to be made after it. What was made of
    /// it before is only shown again.
    pub(super) fn repeat(&mut self, clip: Clip, studio: &mut Studio) {
        if self.radar.reading.is_some() {
            return;
        }
        self.radar.watched = None;
        let folder = self.radar.folder.join("breakdowns");
        if let Some(taken) = breakdown::kept(&folder, &clip) {
            self.radar.taken = Some((clip, taken));
            return;
        }
        // Said before anything is fetched: half of a clip is what is said.
        let Some(model) = ear::model(studio) else {
            studio.notify(&t("captions.downloadTranscriberModelFirst"), true);
            return;
        };
        let dirs = studio.host.dirs.clone();
        let transcriber = Arc::clone(&studio.host.transcriber);
        let cancel: Arc<AtomicBool> = Arc::default();
        self.radar.reading = Some((Reading::Clip(Stage::Fetching), Arc::clone(&cancel)));
        let language = language();
        if !start(move || {
            let hear = |video: &Path, seconds: f64| {
                let request = concat_speech::transcribe::TranscribeRequest {
                    path: video.to_string_lossy().into_owned(),
                    audio_stream: None,
                    source_start: 0.0,
                    window: seconds,
                    model_id: model,
                    language: None,
                };
                ear::write_down(&dirs, &transcriber, &request).map(words)
            };
            let now = |stage| tell(MakeMsg::ClipStage(stage));
            let taken = breakdown::study(&clip, &folder, &language, hear, &now, &cancel);
            tell(MakeMsg::ClipTaken(Box::new(
                taken.map(|taken| (clip, taken)),
            )));
        }) {
            self.radar.reading = None;
            studio.notify(&t("trends.notStudied"), true);
        }
    }

    pub(super) fn clip_stage(&mut self, now: Stage) {
        if let Some((Reading::Clip(stage), _)) = &mut self.radar.reading {
            *stage = now;
        }
    }

    pub(super) fn clip_taken(&mut self, found: Taken, studio: &mut Studio) {
        self.radar.reading = None;
        let said = match found {
            Ok(taken) => {
                self.radar.taken = Some(taken);
                None
            }
            Err(Trouble::NotFetched) => Some(t("breakdown.notFetched")),
            Err(Trouble::Failed(why)) => Some(tf("breakdown.failed", &[&why])),
            Err(Trouble::Eyes(error)) => eyes_trouble(&error),
        };
        if let Some(said) = said {
            studio.notify(&said, true);
        }
    }
}

/// The words of `segments`, or the segments themselves where a recogniser
/// did not time each word.
fn words(segments: Vec<concat_speech::transcribe::Segment>) -> Vec<Word> {
    let word = |start, end, text: String| Word { start, end, text };
    segments
        .into_iter()
        .flat_map(|segment| {
            if segment.words.is_empty() {
                vec![word(segment.start, segment.end, segment.text)]
            } else {
                let words = segment.words.into_iter();
                words
                    .map(|heard| word(heard.start, heard.end, heard.text))
                    .collect()
            }
        })
        .collect()
}

/// A second of a clip: 0:07,4.
pub(super) fn second(at: f64) -> String {
    let tenths = (at * 10.0).round() as u64;
    let (minutes, rest) = (tenths / 600, tenths % 600);
    let point = t("format.point");
    format!("{minutes}:{:02}{point}{}", rest / 10, rest % 10)
}

/// How a shot begins, in words; the first does not need any.
pub(super) fn joint(joint: breakdown::Joint) -> String {
    match joint {
        breakdown::Joint::First => String::new(),
        breakdown::Joint::Cut => t("breakdown.cut"),
        breakdown::Joint::Soft => t("breakdown.soft"),
    }
}

/// So many pictures of the shots go with the question at most.
const PICTURES: usize = 12;

/// Pictures of the shots, from all over the clip.
fn some_of(taken: &Breakdown) -> Vec<PathBuf> {
    let there: Vec<&PathBuf> = taken
        .shots
        .iter()
        .map(|shot| &shot.picture)
        .filter(|picture| picture.is_file())
        .collect();
    let count = there.len().min(PICTURES);
    (0..count)
        .map(|at| there[at * there.len() / count].clone())
        .collect()
}

/// What Claude is told to begin a film after `clip`: all that was found in
/// it, second by second.
fn film_ask(clip: &Clip, taken: &Breakdown) -> String {
    let shots: Vec<String> = taken
        .shots
        .iter()
        .map(|shot| {
            let how = joint(shot.joint);
            let how = if how.is_empty() {
                how
            } else {
                format!(" ({how})")
            };
            let (from, to) = (second(shot.start), second(shot.end));
            format!("{from}–{to}{how} {}. {}", shot.name, shot.what)
        })
        .collect();
    let lines: Vec<String> = taken
        .lines
        .iter()
        .map(|line| {
            let who = if line.pause {
                t("breakdown.pause")
            } else {
                line.who.clone()
            };
            let (from, to) = (second(line.start), second(line.end));
            let said = if line.text.is_empty() {
                String::new()
            } else {
                format!(" «{}»", line.text)
            };
            format!("{from}–{to} {who}:{said} {} → {}", line.how, line.why)
        })
        .collect();
    let mut ask = tf(
        "breakdown.ask",
        &[
            &clip.owner,
            &format!("{:.0}", taken.seconds),
            &taken.hold,
            &taken.take.join("; "),
            &taken.change.join("; "),
            &shots.join("\n"),
        ],
    );
    if !lines.is_empty() {
        ask.push_str(&format!(
            "\n\n{}:\n{}",
            t("breakdown.dialogue"),
            lines.join("\n")
        ));
    }
    ask
}

/// All of `taken` as a book: what it comes to, the shots, what is said.
fn breakdown_sheets(taken: &Breakdown) -> Vec<Sheet> {
    let text = |text: &str| Cell::Text(text.to_owned());
    let row = |what: String, said: &str| vec![Cell::Text(what), text(said)];
    let round = |seconds: f64| Cell::Number((seconds * 100.0).round() / 100.0);
    let mut rows = vec![
        vec![t("make.colLink"), taken.link.clone()]
            .into_iter()
            .map(|cell| {
                if cell.starts_with("https://") {
                    Cell::Link(cell)
                } else {
                    Cell::Text(cell)
                }
            })
            .collect(),
        row(t("breakdown.hold"), &taken.hold),
    ];
    rows.extend(taken.take.iter().map(|said| row(t("breakdown.take"), said)));
    let changes = taken.change.iter();
    rows.extend(changes.map(|said| row(t("breakdown.change"), said)));
    let mut sheets = vec![
        Sheet {
            name: t("breakdown.title"),
            columns: vec![(format!("@{}", taken.owner), 30), (String::new(), 140)],
            rows,
        },
        Sheet {
            name: t("breakdown.shots"),
            columns: vec![
                (t("breakdown.from"), 12),
                (t("breakdown.to"), 12),
                (t("breakdown.joint"), 16),
                (t("breakdown.shot"), 34),
                (t("breakdown.what"), 110),
            ],
            rows: taken
                .shots
                .iter()
                .map(|shot| {
                    vec![
                        round(shot.start),
                        round(shot.end),
                        Cell::Text(joint(shot.joint)),
                        text(&shot.name),
                        text(&shot.what),
                    ]
                })
                .collect(),
        },
    ];
    if !taken.lines.is_empty() {
        sheets.push(Sheet {
            name: t("breakdown.dialogue"),
            columns: vec![
                (t("breakdown.from"), 12),
                (t("breakdown.to"), 12),
                (t("breakdown.who"), 18),
                (t("breakdown.said"), 60),
                (t("breakdown.how"), 60),
                (t("breakdown.why"), 60),
            ],
            rows: taken
                .lines
                .iter()
                .map(|line| {
                    vec![
                        round(line.start),
                        round(line.end),
                        if line.pause {
                            Cell::Text(t("breakdown.pause"))
                        } else {
                            text(&line.who)
                        },
                        text(&line.text),
                        text(&line.how),
                        text(&line.why),
                    ]
                })
                .collect(),
        });
    }
    sheets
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

/// What the clips of the last `days` are called.
pub(super) fn trends_title(days: i64) -> String {
    match days {
        ..=1 => t("trends.daily"),
        2 => t("trends.twoDays"),
        _ => t("trends.weekly"),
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
    fn a_minute_has_sixty_seconds() {
        let shown = |at| second(at).replace(&t("format.point"), ",");
        assert_eq!(shown(7.44), "0:07,4");
        assert_eq!(shown(59.96), "1:00,0");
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
        let taken = Breakdown {
            shots: vec![breakdown::Shot::default()],
            lines: vec![breakdown::Line::default()],
            ..Breakdown::default()
        };
        let mut sheets = breakdown_sheets(&taken);
        sheets.extend([week, channels_sheet(&channels), overview(&channels), study]);
        for sheet in sheets {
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

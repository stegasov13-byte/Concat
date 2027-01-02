// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The phone's link tab: a clip from Instagram, Facebook or YouTube is
//! fetched by the computer, for the phone to keep or to be written down;
//! see [`concat_host::links`].
//!
//! The work goes on whether the phone looks or not, and what came of it is
//! kept until the next link, over a restart too.

use super::phone::{Done, name_of};
use super::*;
use concat_core::Halt;
use concat_host::awake::Awake;
use concat_host::links::{self, Clip, Part, Ready, Site, Trouble};
use concat_speech::JobStage;
use concat_speech::transcribe::TranscribeRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What came of the last link.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The link as it was accepted.
    link: String,
    /// The name of its folder.
    place: String,
    clip: Option<Clip>,
    video: Option<Ready>,
    /// What is said in it; empty when nobody speaks.
    text: Option<String>,
}

/// What is being done for the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Look,
    Video,
    Text,
}

/// How far that is; the numbers are hundredths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Tools(u8),
    Asking,
    Bringing(u8),
    Making(u8),
    Hearing(u8),
}

/// What the work tells of itself.
#[derive(Debug)]
pub(crate) enum News {
    Stage(Stage),
    Looked(Result<Clip, Trouble>),
    Video(Result<Ready, Trouble>),
    Text(Result<String, NoText>),
}

/// Why nothing was written down.
#[derive(Debug)]
pub(crate) enum NoText {
    Fetch(Trouble),
    Hear,
}

/// The link tab, as the window holds it.
#[derive(Debug, Default)]
pub(super) struct Link {
    folder: PathBuf,
    kept: Kept,
    work: Option<(Work, Stage, Arc<AtomicBool>)>,
    /// Counts the work, so that what an earlier one still says is not
    /// taken for the present one's.
    run: u64,
    /// What went wrong last, in the person's words.
    trouble: String,
}

const KEPT: &str = "kept.json";

impl Link {
    pub(super) fn open(data: &Path) -> Self {
        let folder = data.join("links");
        let kept: Kept = std::fs::read(folder.join(KEPT))
            .ok()
            .and_then(|held| serde_json::from_slice(&held).ok())
            .unwrap_or_default();
        Self {
            folder,
            kept,
            ..Self::default()
        }
    }

    fn save(&self) {
        let written = serde_json::to_vec(&self.kept)
            .map_err(std::io::Error::other)
            .and_then(|held| {
                std::fs::create_dir_all(&self.folder)?;
                std::fs::write(self.folder.join(KEPT), held)
            });
        if let Err(error) = written {
            log::warn!("links: {}: {error}", self.folder.display());
        }
    }

    fn place(&self) -> PathBuf {
        self.folder.join("clips").join(&self.kept.place)
    }

    pub(super) fn at_work(&self) -> bool {
        self.work.is_some()
    }

    /// The files the phone may ask for.
    pub(super) fn files(&self) -> impl Iterator<Item = &PathBuf> {
        let cover = self.kept.clip.iter().map(|clip| &clip.picture);
        cover
            .chain(self.kept.video.iter().map(|video| &video.file))
            .filter(|file| !file.as_os_str().is_empty())
    }

    /// What the phone shows of it.
    pub(super) fn state(&self) -> Value {
        let named = |file: &Path| match file.is_file() {
            true => Value::from(name_of(file)),
            false => Value::Null,
        };
        let clip = self.kept.clip.as_ref().map(|clip| {
            json!({
                "title": clip.title,
                "owner": clip.owner,
                "site": clip.site,
                "seconds": clip.seconds,
                "picture": named(&clip.picture),
            })
        });
        let video = self
            .kept
            .video
            .as_ref()
            .filter(|video| video.file.is_file())
            .map(|video| {
                json!({
                    "file": name_of(&video.file),
                    "width": video.width,
                    "height": video.height,
                    "bytes": video.bytes,
                })
            });
        let doing = self.work.as_ref().map(|(work, stage, cancel)| {
            let (what, share) = told(*work, *stage);
            let stopping = cancel.load(Ordering::Relaxed);
            json!({
                "what": if stopping { "Останавливаю" } else { what },
                "share": share.filter(|_| !stopping),
                "stopping": stopping,
            })
        });
        json!({
            "link": self.kept.link,
            "clip": clip,
            "doing": doing,
            "trouble": self.trouble,
            "video": video,
            "text": self.kept.text,
        })
    }

    /// Begins `work`; returns its number and how it is stopped.
    fn begin(&mut self, work: Work, stage: Stage) -> (u64, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.run += 1;
        self.trouble.clear();
        self.work = Some((work, stage, Arc::clone(&cancel)));
        (self.run, cancel)
    }

    /// Takes in what the work of number `run` says.
    pub(super) fn heard(&mut self, run: u64, news: News) {
        if run != self.run {
            return;
        }
        let site = self.site();
        let wrong = |trouble| said(trouble, site);
        let trouble = match news {
            News::Stage(now) => {
                if let Some((_, stage, _)) = &mut self.work {
                    *stage = now;
                }
                return;
            }
            News::Looked(Ok(clip)) => {
                self.kept.clip = Some(clip);
                String::new()
            }
            News::Video(Ok(video)) => {
                self.kept.video = Some(video);
                String::new()
            }
            News::Text(Ok(text)) => {
                self.kept.text = Some(text);
                String::new()
            }
            News::Looked(Err(trouble))
            | News::Video(Err(trouble))
            | News::Text(Err(NoText::Fetch(trouble))) => wrong(trouble),
            News::Text(Err(NoText::Hear)) => {
                "Не получилось распознать речь. Попробуйте ещё раз.".to_owned()
            }
        };
        self.work = None;
        self.trouble = trouble;
        self.save();
    }

    fn site(&self) -> &'static str {
        links::accepted(&self.kept.link).map_or("Сайт", |(_, site)| site.name())
    }

    /// Makes room for another link.
    fn clear(&mut self, link: String) {
        // What was fetched before goes with its link, and with it whatever
        // was left behind by a program that was closed meanwhile.
        let clips = self.folder.join("clips");
        if let Err(error) = std::fs::remove_dir_all(&clips)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("links: {}: {error}", clips.display());
        }
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_millis());
        self.kept = Kept {
            link,
            place: format!("{now}"),
            ..Kept::default()
        };
        self.save();
    }
}

/// The work in words, and how far it is when that is known.
fn told(work: Work, stage: Stage) -> (&'static str, Option<u8>) {
    match stage {
        Stage::Tools(share) => ("Готовлю программу загрузки", Some(share)),
        Stage::Asking => ("Ищу ролик", None),
        Stage::Bringing(share) if work == Work::Text => ("Беру звук ролика", Some(share)),
        Stage::Bringing(share) => ("Скачиваю на Mac", Some(share)),
        Stage::Making(0) => ("Собираю видео", None),
        Stage::Making(share) => ("Готовлю видео для телефона", Some(share)),
        Stage::Hearing(share) => ("Записываю текст", Some(share)),
    }
}

/// What went wrong, in the person's words.
fn said(trouble: Trouble, site: &str) -> String {
    match trouble {
        // They know.
        Trouble::Cancelled => String::new(),
        Trouble::BadLink => BAD_LINK.to_owned(),
        Trouble::Offline => {
            "Нет связи с интернетом на Mac. Проверьте сеть и попробуйте ещё раз.".to_owned()
        }
        Trouble::SignIn => format!(
            "{site} не показывает этот ролик без входа в аккаунт, или ролик удалён. Скачать его нельзя."
        ),
        Trouble::Private => "Ролик закрыт: автор показывает его не всем.".to_owned(),
        Trouble::Gone => "Ролика по этой ссылке нет: он удалён или адрес неполный.".to_owned(),
        Trouble::Region => "Этот ролик не показывают в вашей стране.".to_owned(),
        Trouble::NoVideo => "По этой ссылке нет видео. Нужна ссылка на сам ролик.".to_owned(),
        Trouble::Live => "Это прямой эфир. Скачать можно, когда он закончится.".to_owned(),
        Trouble::Tools => {
            "Не получилось загрузить программу для скачивания. Попробуйте позже.".to_owned()
        }
        Trouble::Full => "На Mac закончилось место на диске.".to_owned(),
        Trouble::Failed => {
            format!("{site} не отдал этот ролик. Попробуйте ещё раз или другую ссылку.")
        }
    }
}

const BAD_LINK: &str =
    "Ссылка не подходит. Нужна ссылка на ролик из Instagram, Facebook или YouTube.";

fn hundredth(share: f64) -> u8 {
    // Whole only once it is over.
    (share * 100.0).clamp(0.0, 99.0) as u8
}

/// Tells the window of a stage once, not for every byte.
fn teller(run: u64) -> impl Fn(Stage) + Clone + Send + 'static {
    let last = Arc::new(std::sync::Mutex::new(None));
    move |stage| {
        let mut last = last.lock().unwrap_or_else(|held| held.into_inner());
        if last.replace(stage) != Some(stage) {
            tell(MakeMsg::Link(run, News::Stage(stage)));
        }
    }
}

/// What fetching takes, off the event loop.
struct Errand {
    tools: PathBuf,
    place: PathBuf,
    clip: Clip,
    site: Site,
    cancel: Arc<AtomicBool>,
}

impl Errand {
    fn bring(&self, part: Part, now: &dyn Fn(Stage)) -> Result<Vec<PathBuf>, Trouble> {
        let tools = links::tools(&self.tools, self.site, &self.cancel, &|share| {
            now(Stage::Tools(hundredth(share)));
        })?;
        now(Stage::Bringing(0));
        links::bring(
            &tools,
            &self.clip,
            part,
            &self.place,
            &self.cancel,
            &|share| {
                now(Stage::Bringing(hundredth(share)));
            },
        )
    }

    fn video(&self, now: &dyn Fn(Stage)) -> Result<Ready, Trouble> {
        let parts = self.bring(Part::Whole, now)?;
        now(Stage::Making(0));
        let ready = links::finish(&parts, &self.place, &self.cancel, &|share| {
            now(Stage::Making(hundredth(share)));
        });
        self.sweep();
        ready
    }

    /// Where the sound is, and how long; nothing for a clip without one.
    fn sound(
        &self,
        video: Option<PathBuf>,
        now: &dyn Fn(Stage),
    ) -> Result<Option<(PathBuf, f64)>, Trouble> {
        let file = match video {
            Some(video) => video,
            None => match self.bring(Part::Sound, now) {
                Ok(parts) => parts.into_iter().next().ok_or(Trouble::Failed)?,
                // The site has the clip, and no sound with it.
                Err(Trouble::NoVideo) => return Ok(None),
                Err(trouble) => return Err(trouble),
            },
        };
        let length = links::sound_of(&file)?;
        Ok(length.map(|length| {
            let length = length.max(self.clip.seconds);
            (file, if length > 0.0 { length } else { links::PIECE })
        }))
    }

    fn sweep(&self) {
        let _ = std::fs::remove_dir_all(self.place.join("parts"));
    }
}

impl MakePane {
    /// What the phone asks of its link tab.
    pub(super) fn phone_link(&mut self, order: &Value, studio: &Studio) -> Done {
        let what = order["do"].as_str().unwrap_or_default();
        if what == "link-stop" {
            if let Some((_, _, cancel)) = &self.link.work {
                cancel.store(true, Ordering::Relaxed);
            }
            return Ok(json!({}));
        }
        if self.link.at_work() {
            return Err("Mac ещё занят прошлой ссылкой. Дождитесь или остановите.".to_owned());
        }
        if what == "link-look" {
            let text = order["link"].as_str().unwrap_or_default();
            let (link, site) = links::accepted(text).ok_or(BAD_LINK)?;
            self.look_at(link, site, studio);
            return Ok(json!({}));
        }

        let gone = "Сначала вставьте ссылку и нажмите ОК.";
        let clip = self.link.kept.clip.clone().ok_or(gone)?;
        let (_, site) = links::accepted(&clip.link).ok_or(gone)?;
        let model = match what {
            "link-text" => Some(ear::model(studio).ok_or_else(|| {
                "На Mac не скачана модель распознавания речи. Скачайте её: Настройки › Распознавание."
                    .to_owned()
            })?),
            _ => None,
        };
        let work = match model {
            Some(_) => Work::Text,
            None => Work::Video,
        };
        let (run, cancel) = self.link.begin(work, Stage::Bringing(0));
        let errand = Errand {
            tools: self.link.folder.join("tools"),
            place: self.link.place(),
            clip,
            site,
            cancel,
        };
        let now = teller(run);
        let begun = match model {
            None => start(move || {
                let _awake = Awake::hold();
                let video = errand.video(&now);
                tell(MakeMsg::Link(run, News::Video(video)));
            }),
            Some(model) => {
                let video = self.link.kept.video.as_ref();
                let video = video
                    .map(|video| video.file.clone())
                    .filter(|file| file.is_file());
                let dirs = studio.host.dirs.clone();
                let transcriber = Arc::clone(&studio.host.transcriber);
                start(move || {
                    let _awake = Awake::hold();
                    let text = match errand.sound(video, &now) {
                        Err(trouble) => Err(NoText::Fetch(trouble)),
                        Ok(None) => Ok(String::new()),
                        Ok(Some((file, length))) => {
                            write_all(&dirs, &transcriber, model, &file, length, &errand, &now)
                        }
                    };
                    errand.sweep();
                    tell(MakeMsg::Link(run, News::Text(text)));
                })
            }
        };
        self.begun(begun)
    }

    fn look_at(&mut self, link: String, site: Site, _studio: &Studio) {
        self.link.clear(link.clone());
        let (run, cancel) = self.link.begin(Work::Look, Stage::Asking);
        let (tools, place) = (self.link.folder.join("tools"), self.link.place());
        let now = teller(run);
        let begun = start(move || {
            let _awake = Awake::hold();
            let found = links::tools(&tools, site, &cancel, &|share| {
                now(Stage::Tools(hundredth(share)));
            })
            .and_then(|tools| {
                now(Stage::Asking);
                links::look(&tools, &link, site, &place, &cancel)
            });
            tell(MakeMsg::Link(run, News::Looked(found)));
        });
        let _ = self.begun(begun);
    }

    fn begun(&mut self, begun: bool) -> Done {
        if begun {
            return Ok(json!({}));
        }
        self.link.work = None;
        Err("Mac перегружен. Попробуйте ещё раз.".to_owned())
    }
}

/// Writes down all `length` seconds of `file`.
fn write_all(
    dirs: &AppDirs,
    transcriber: &concat_speech::transcribe::Transcriber,
    model: String,
    file: &Path,
    length: f64,
    errand: &Errand,
    now: &(impl Fn(Stage) + Clone + Send + 'static),
) -> Result<String, NoText> {
    now(Stage::Hearing(0));
    let program = std::env::current_exe().ok();
    let all = links::all_heard(length, &mut |from, window| {
        if errand.cancel.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let request = TranscribeRequest {
            path: file.to_string_lossy().into_owned(),
            audio_stream: None,
            source_start: from,
            window,
            model_id: model.clone(),
            language: None,
        };
        let now = now.clone();
        let progress = move |stage: JobStage| {
            if let JobStage::Working { done, .. } = stage {
                now(Stage::Hearing(hundredth(
                    (from + f64::from(done) * window) / length,
                )));
            }
        };
        let apart = program.as_ref().and_then(|program| {
            let progress = progress.clone();
            concat_speech::apart::transcribe_until(
                program,
                dirs,
                &request,
                &errand.cancel,
                progress,
            )
        });
        let heard = match apart {
            Some(heard) => heard,
            None => transcriber.transcribe(dirs, &request, progress),
        }?;
        Ok(heard
            .into_iter()
            .map(|segment| (segment.start, segment.end, segment.text))
            .collect())
    });
    all.map_err(|halt| match halt {
        Halt::Cancelled => NoText::Fetch(Trouble::Cancelled),
        Halt::Failed(why) => {
            log::warn!("links: nothing was written down: {why}");
            NoText::Hear
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder that goes with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("tarvelo-link-{}-{number}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).expect("a folder");
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at_work(link: &mut Link, work: Work) -> u64 {
        link.clear("https://www.youtube.com/watch?v=a".to_owned());
        link.begin(work, Stage::Asking).0
    }

    #[test]
    fn what_came_is_there_after_a_restart_and_no_path_is_told() {
        let dir = Folder::new();
        let mut link = Link::open(dir.0.as_path());
        let run = at_work(&mut link, Work::Look);
        std::fs::create_dir_all(link.place()).expect("a folder");
        let (picture, file) = (link.place().join("a.jpg"), link.place().join("a.mp4"));
        std::fs::write(&picture, b"p").expect("written");
        std::fs::write(&file, b"v").expect("written");
        let clip = Clip {
            title: "Titel".into(),
            picture: picture.clone(),
            ..Clip::default()
        };
        link.heard(run, News::Looked(Ok(clip)));
        let run = link.begin(Work::Video, Stage::Bringing(0)).0;
        link.heard(run, News::Stage(Stage::Bringing(64)));
        assert_eq!(link.state()["doing"]["share"], 64);
        let ready = Ready {
            file: file.clone(),
            bytes: 1,
            ..Ready::default()
        };
        link.heard(run, News::Video(Ok(ready)));
        let run = link.begin(Work::Text, Stage::Hearing(0)).0;
        link.heard(run, News::Text(Ok("Hallo".into())));

        let link = Link::open(dir.0.as_path());
        let state = link.state();
        assert_eq!(state["clip"]["title"], "Titel");
        assert_eq!(state["text"], "Hallo");
        assert_eq!(state["video"]["file"], name_of(&file));
        assert_eq!(state["doing"], Value::Null);
        assert!(
            !state
                .to_string()
                .contains(&*dir.0.as_path().to_string_lossy())
        );
        assert_eq!(link.files().collect::<Vec<_>>(), [&picture, &file]);
        // A file that is gone is not offered.
        std::fs::remove_file(&file).expect("removed");
        assert_eq!(link.state()["video"], Value::Null);
    }

    #[test]
    fn what_was_stopped_or_is_over_says_nothing_more() {
        let dir = Folder::new();
        let mut link = Link::open(dir.0.as_path());
        let old = at_work(&mut link, Work::Look);
        link.heard(old, News::Looked(Err(Trouble::Cancelled)));
        assert!(!link.at_work() && link.trouble.is_empty());
        let run = at_work(&mut link, Work::Look);
        link.heard(old, News::Looked(Ok(Clip::default())));
        assert!(link.at_work() && link.kept.clip.is_none());
        link.heard(run, News::Looked(Err(Trouble::SignIn)));
        assert!(link.trouble.starts_with("YouTube не показывает"));
    }

    #[test]
    fn another_link_takes_the_place_of_the_last() {
        let dir = Folder::new();
        let mut link = Link::open(dir.0.as_path());
        at_work(&mut link, Work::Look);
        let first = link.place();
        std::fs::create_dir_all(&first).expect("a folder");
        let tools = link.folder.join("tools");
        std::fs::create_dir_all(&tools).expect("a folder");
        link.clear("https://youtu.be/b".to_owned());
        assert!(!first.exists() && tools.exists());
    }
}

use super::*;
use ardia_state::live::{LiveFolderKind, LiveState, PullRequestSection, show_all_key};
use ardia_ui::sidebar::live_folders::{COST_MODE, COST_ROWS};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const MODES: [(u8, &str); 3] = [(0, "main"), (1, "old-cache"), (2, "new-cache")];
const SECTIONS: [PullRequestSection; 3] = [
    PullRequestSection::Authored,
    PullRequestSection::Review,
    PullRequestSection::Team,
];
const STEP: Duration = Duration::from_micros(8_333);

struct Scene {
    shot: Shot,
    live: LiveState,
    tabs: Vec<TabId>,
}

fn use_mode(mode: u8) {
    COST_MODE.store(mode, Ordering::Relaxed);
}

fn scene(sizes: &[usize], show_all: bool) -> Scene {
    let mut live = LiveState::default();
    let mut tabs = Vec::new();
    let mut shot = Shot::open(|host, window| {
        let profile = host
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("the window")
            .profile_id
            .clone();
        tabs = titled_tabs(host, window, 30);
        for (at, size) in sizes.iter().enumerate() {
            let folder = live.create_folder(
                format!("lf{at}"),
                profile.as_str(),
                LiveFolderKind::PullRequests,
                None,
                at as i64,
            );
            let items = (0..*size)
                .map(|n| {
                    let number = (at * 1_000 + n + 1) as u64;
                    drag_and_drop::stacked_pr(
                        number,
                        &format!("Sessions: move part {number} of the store onto the API"),
                        SECTIONS[n % 3],
                        (&format!("branch-{number}"), "main"),
                    )
                })
                .collect();
            live.apply_fetch(
                &folder,
                items,
                &HashMap::new(),
                1,
                &HashSet::new(),
                &HashSet::new(),
            );
            if show_all {
                for section in SECTIONS {
                    live.show_all_in(show_all_key(&folder, section.key()), window.as_str());
                }
            }
        }
        host.set_live(live.clone());
    });
    shot.cx
        .simulate_window_resize(shot.handle, gpui::size(gpui::px(1280.), gpui::px(900.)));
    shot.settle();
    Scene { shot, live, tabs }
}

#[derive(Default)]
struct Samples {
    event_and_draw: Vec<Duration>,
    whole_frame: Vec<Duration>,
    rows: u64,
}

impl Samples {
    fn frame(&mut self, shot: &mut Shot, cause: impl FnOnce(&mut Shot)) {
        let rows = COST_ROWS.load(Ordering::Relaxed);
        let started = Instant::now();
        cause(shot);
        shot.cx.run_until_parked();
        let drawn = started.elapsed();
        shot.cx.simulate_display_frame(shot.handle);
        let whole = started.elapsed();
        self.event_and_draw.push(drawn);
        self.whole_frame.push(whole);
        self.rows += COST_ROWS.load(Ordering::Relaxed) - rows;
        shot.cx.advance_clock(STEP);
        ardia_ui::sidebar::motion_clock::advance(STEP);
    }

    fn absorb(&mut self, other: Samples) {
        self.event_and_draw.extend(other.event_and_draw);
        self.whole_frame.extend(other.whole_frame);
        self.rows += other.rows;
    }
}

fn wants_frame(shot: &mut Shot) -> bool {
    shot.cx.run_until_parked();
    shot.cx
        .update_window(shot.handle, |_, window, _| {
            window.pending_frame_demand().wants_frame()
        })
        .expect("the window is open")
}

fn send(shot: &mut Shot, input: PlatformInput) {
    shot.cx
        .update_window(shot.handle, |_, window, cx| {
            window.dispatch_event(input, cx);
        })
        .expect("the window is open");
}

fn point_at(shot: &mut Shot, y: f32) {
    send(
        shot,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: gpui::point(gpui::px(110.), gpui::px(y)),
            pressed_button: None,
            modifiers: Modifiers::none(),
        }),
    );
}

fn scroll(shot: &mut Shot, dy: f32) {
    send(
        shot,
        PlatformInput::Scroll(gpui::ScrollEvent {
            position: gpui::point(gpui::px(110.), gpui::px(450.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
            gesture_phase: gpui::ScrollPhase::Changed,
            ..Default::default()
        }),
    );
}

fn quiet(scene: &mut Scene) {
    for _ in 0..40 {
        if !wants_frame(&mut scene.shot) {
            break;
        }
        Samples::default().frame(&mut scene.shot, |_| {});
    }
}

fn hovering(scene: &mut Scene) -> Samples {
    let mut samples = Samples::default();
    for n in 0..70 {
        samples.frame(&mut scene.shot, |shot| {
            point_at(shot, 130. + n as f32 * 10.)
        });
    }
    quiet(scene);
    samples
}

fn scrolling(scene: &mut Scene) -> Samples {
    let mut samples = Samples::default();
    point_at(&mut scene.shot, 450.);
    quiet(scene);
    for n in 0..80 {
        let dy = if n < 40 { -24. } else { 24. };
        samples.frame(&mut scene.shot, |shot| scroll(shot, dy));
    }
    quiet(scene);
    samples
}

fn switching_tabs(scene: &mut Scene) -> Samples {
    let mut samples = Samples::default();
    for n in 0..16 {
        let tab = scene.tabs[(n * 7) % scene.tabs.len()].clone();
        samples.frame(&mut scene.shot, |shot| {
            shot.host.dispatch(Action::ActivateTab { tab });
        });
        for _ in 0..12 {
            if !wants_frame(&mut scene.shot) {
                break;
            }
            samples.frame(&mut scene.shot, |_| {});
        }
    }
    quiet(scene);
    samples
}

fn folding(scene: &mut Scene) -> Samples {
    let mut samples = Samples::default();
    for collapsed in [true, false] {
        scene
            .live
            .update_folder("lf0", |folder| folder.collapsed = collapsed);
        let live = scene.live.clone();
        samples.frame(&mut scene.shot, |shot| shot.host.set_live(live));
        for _ in 0..40 {
            if !wants_frame(&mut scene.shot) {
                break;
            }
            samples.frame(&mut scene.shot, |_| {});
        }
    }
    quiet(scene);
    samples
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}

fn at(sorted: &[Duration], share: f64) -> f64 {
    ms(sorted[((sorted.len() - 1) as f64 * share).round() as usize])
}

fn median_of(values: &[Duration]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort();
    at(&sorted, 0.5)
}

type Scenario = (&'static str, fn(&mut Scene) -> Samples);

fn measure(label: &str, sizes: &[usize], show_all: bool, rounds: usize) {
    const SCENARIOS: [Scenario; 4] = [
        ("hover", hovering),
        ("scroll", scrolling),
        ("switch", switching_tabs),
        ("fold", folding),
    ];
    use_mode(0);
    let mut scene = scene(sizes, show_all);
    let mut kept: HashMap<(&str, u8), Samples> = HashMap::new();
    let mut medians: HashMap<(&str, u8), Vec<f64>> = HashMap::new();
    for round in 0..=rounds {
        for turn in 0..MODES.len() {
            let mode = MODES[(round + turn) % MODES.len()].0;
            use_mode(mode);
            scene.shot.settle();
            quiet(&mut scene);
            for (name, run) in SCENARIOS {
                let samples = run(&mut scene);
                if round == 0 {
                    continue;
                }
                medians
                    .entry((name, mode))
                    .or_default()
                    .push(median_of(&samples.whole_frame));
                kept.entry((name, mode)).or_default().absorb(samples);
            }
        }
    }
    for (name, _) in SCENARIOS {
        for (mode, title) in MODES {
            let samples = kept.get_mut(&(name, mode)).expect("samples");
            samples.event_and_draw.sort();
            samples.whole_frame.sort();
            let by_round = &medians[&(name, mode)];
            let low = by_round.iter().copied().fold(f64::MAX, f64::min);
            let high = by_round.iter().copied().fold(0., f64::max);
            println!(
                "COST {label:<14} {name:<7} {title:<10} frames {:>5}  draw p50 {:>6.3} p95 {:>6.3}  frame p50 {:>6.3} p95 {:>6.3} max {:>7.3}  round medians {low:.3}..{high:.3}  live rows/frame {:.1}",
                samples.whole_frame.len(),
                at(&samples.event_and_draw, 0.5),
                at(&samples.event_and_draw, 0.95),
                at(&samples.whole_frame, 0.5),
                at(&samples.whole_frame, 0.95),
                at(&samples.whole_frame, 1.0),
                samples.rows as f64 / samples.whole_frame.len() as f64,
            );
        }
    }
}

type Picture = (String, image::RgbaImage);

fn take(scene: &mut Scene, name: String, pictures: &mut Vec<Picture>) {
    scene.shot.cx.run_until_parked();
    scene.shot.cx.simulate_display_frame(scene.shot.handle);
    let (image, scale) = scene.shot.capture();
    let width = ((300. * scale) as u32).min(image.width());
    let crop = image::imageops::crop_imm(&image, 0, 0, width, image.height()).to_image();
    pictures.push((name, crop));
}

fn step() {
    ardia_ui::sidebar::motion_clock::advance(FRAME);
}

fn film(scene: &mut Scene, name: &str, frames: usize, pictures: &mut Vec<Picture>) {
    for n in 0..frames {
        take(scene, format!("{name}-{n:02}"), pictures);
        scene.shot.cx.advance_clock(FRAME);
        step();
    }
}

fn set_collapsed(scene: &mut Scene, collapsed: bool) {
    scene
        .live
        .update_folder("lf0", |folder| folder.collapsed = collapsed);
    let live = scene.live.clone();
    scene.shot.host.set_live(live);
}

fn pictures_of(mode: u8) -> Vec<Picture> {
    use_mode(mode);
    let mut scene = scene(&[20, 35], false);
    let mut pictures = Vec::new();
    quiet(&mut scene);
    take(&mut scene, "rest".into(), &mut pictures);
    for y in [150., 215., 330.] {
        point_at(&mut scene.shot, y);
        film(&mut scene, &format!("hover-{y}"), 12, &mut pictures);
    }
    point_at(&mut scene.shot, 880.);
    film(&mut scene, "hover-gone", 14, &mut pictures);
    for n in 0..5 {
        scroll(&mut scene.shot, -60.);
        film(&mut scene, &format!("scroll-{n}"), 2, &mut pictures);
    }
    for _ in 0..5 {
        scroll(&mut scene.shot, 60.);
    }
    film(&mut scene, "scrolled-back", 6, &mut pictures);
    set_collapsed(&mut scene, true);
    film(&mut scene, "fold", 26, &mut pictures);
    set_collapsed(&mut scene, false);
    film(&mut scene, "unfold", 26, &mut pictures);
    let (opened, plain) = (scene.tabs[0].clone(), scene.tabs[1].clone());
    scene.shot.host.dispatch(Action::SetTabLiveItem {
        tab: opened.clone(),
        live_item: Some(ardia_state::model::LiveItem {
            folder_id: "lf0".into(),
            item_id: "acme/app#1".into(),
            completed: false,
        }),
        home: Some(Some("https://github.com/acme/app/pull/1".into())),
    });
    scene
        .shot
        .host
        .dispatch(Action::ActivateTab { tab: opened });
    film(&mut scene, "item-open", 20, &mut pictures);
    set_collapsed(&mut scene, true);
    film(&mut scene, "fold-keeping-item", 26, &mut pictures);
    scene.shot.host.dispatch(Action::ActivateTab { tab: plain });
    film(&mut scene, "kept-item-leaves", 26, &mut pictures);
    pictures
}

fn changed_pixels(left: &image::RgbaImage, right: &image::RgbaImage) -> usize {
    if left.dimensions() != right.dimensions() {
        return usize::MAX;
    }
    left.pixels()
        .zip(right.pixels())
        .filter(|(a, b)| a != b)
        .count()
}

fn compare() {
    let dir = shots_dir();
    let main = pictures_of(0);
    let again = pictures_of(0);
    let old = pictures_of(1);
    let new = pictures_of(2);
    for (title, other) in [
        ("main-again", &again),
        ("old-cache", &old),
        ("new-cache", &new),
    ] {
        let mut different = Vec::new();
        for ((name, expected), (_, image)) in main.iter().zip(other) {
            let changed = changed_pixels(expected, image);
            if changed > 0 {
                different.push(format!("{name}={changed}"));
                if title != "main-again" {
                    expected
                        .save(dir.join(format!("{name}-main.png")))
                        .expect("saved");
                    image
                        .save(dir.join(format!("{name}-{title}.png")))
                        .expect("saved");
                }
            }
        }
        println!(
            "PICTURES {title}: {} of {} differ from main {}",
            different.len(),
            main.len(),
            different.join(" ")
        );
    }
    for name in [
        "rest",
        "hover-215-11",
        "scroll-4-01",
        "fold-06",
        "unfold-06",
        "kept-item-leaves-06",
    ] {
        for (title, set) in [("main", &main), ("old-cache", &old), ("new-cache", &new)] {
            let (_, image) = set.iter().find(|(named, _)| named == name).expect(name);
            image
                .save(dir.join(format!("sheet-{name}-{title}.png")))
                .expect("saved");
        }
    }
}

pub(super) fn run(what: &str) {
    if what == "pictures" {
        compare();
        return;
    }
    let rounds = std::env::var("LIVE_COST_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(9);
    measure("one-20", &[20], false, rounds);
    measure("three-paged", &[20, 35, 50], false, rounds);
    measure("three-show-all", &[20, 35, 50], true, rounds);
    println!("COST done");
}

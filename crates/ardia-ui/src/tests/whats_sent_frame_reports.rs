use crate::settings::data::whats_sent_groups;

#[test]
fn whats_sent_says_frame_stutter_reports_are_capped_at_six_a_minute() {
    let groups = whats_sent_groups();
    let speed = groups
        .iter()
        .find(|(title, _)| *title == "Speed")
        .expect("the Speed group")
        .1;
    for terms in [
        &["missed refresh", "at most six a minute"][..],
        &[
            "slow frame",
            "at most six a minute",
            "next one says how many",
        ],
    ] {
        assert!(
            speed
                .iter()
                .any(|line| terms.iter().all(|term| line.contains(*term))),
            "missing disclosure for {terms:?}"
        );
    }
}

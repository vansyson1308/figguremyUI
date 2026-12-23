//! What the rules find, in words for somebody who has never read the rules: one sentence for what
//! is wrong and one for what to do next, in the language of the interface. The rule's own message,
//! what it measured and its suggestion are the engine's, in English and written for whoever mends
//! the file by command: they are one click away, under "Details".

use egui::Ui;
use serde_json::Value;

use super::{body, button, part, quiet, strong};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};

/// By rule: what is wrong, and what to do next.
const RULES: [(&str, &str, &str); 26] = [
    (
        "contrast.text",
        tr_noop("The text is hard to read: its colour is too close to what is behind it."),
        tr_noop("Make the text darker or lighter, or change the colour behind it."),
    ),
    ("contrast.unmeasured", tr_noop("The contrast couldn't be measured because what is behind the text isn't one plain colour."), LOOK),
    (
        "text.clipped",
        tr_noop("Some of the text is cut off, so not all of it can be read."),
        tr_noop("Give it more room, or let its box grow with the text."),
    ),
    (
        "text.noFont",
        tr_noop("There is no font to draw this text with, so it can't be checked."),
        tr_noop("Install its font, or choose one this computer has."),
    ),
    ("text.overlap", tr_noop("Two texts are drawn over each other."), tr_noop("Put them in an auto layout, so that one makes room for the other.")),
    (
        "text.brokenWord",
        tr_noop("A word is split over two lines because its box is too narrow."),
        tr_noop("Give it more width, or let the things beside it move to the next line."),
    ),
    (
        "layout.clippedContent",
        tr_noop("Part of this is cut off by the frame around it."),
        tr_noop("Move it inside, make the frame bigger, or let the frame scroll."),
    ),
    (
        "target.small",
        tr_noop("This is small to hit with a finger."),
        tr_noop("Make it bigger, or put a larger transparent area around it that reacts."),
    ),
    (
        "context.missingLink",
        tr_noop("A note in this file points at a layer that is gone."),
        tr_noop("Point it at the layer that took its place, or take the link off."),
    ),
    (
        "context.briefIncomplete",
        tr_noop("The brief doesn't say yet who the design is for, or how you will know that it works."),
        tr_noop("Answer the open questions in the brief with what the people asking for it have said."),
    ),
    (
        "context.untestedAssumption",
        tr_noop("The design rests on assumptions nobody has tested."),
        tr_noop("Treat them as open questions until somebody has looked into them."),
    ),
    (
        "context.staleDecision",
        tr_noop("A decision was made before the brief changed."),
        tr_noop("Read it again: accept it again if it still holds, or change it."),
    ),
    (
        "context.requiredMissing",
        tr_noop("Something the brief requires is missing, hidden, hard to read or not linked to a layer yet."),
        tr_noop("Show it on the screen where it belongs, and link it to its layer in the brief."),
    ),
    (
        "flow.brokenTarget",
        tr_noop("An interaction leads nowhere: what it should open is gone or can't be shown."),
        tr_noop("Choose where it goes, or take the interaction off."),
    ),
    ("flow.deadEnd", tr_noop("People who get to this screen can't go on or back."), tr_noop("Add a way out, or declare that the flow may end here.")),
    (
        "flow.trappedOverlay",
        tr_noop("Once this overlay is open, there is no way to close it."),
        tr_noop("Add a close button, or let a click outside close it."),
    ),
    (
        "flow.unreachable",
        tr_noop("No path leads to this screen."),
        tr_noop("Link to it from another screen, start a flow on it, or take it out of the prototype."),
    ),
    ("flow.noStart", tr_noop("Nothing says where the prototype starts."), tr_noop("Choose the first screen and start a flow on it.")),
    (
        "scenario.fails",
        tr_noop("A scenario doesn't go the way it was written down."),
        tr_noop("Run it and show its steps to see which one went differently. Then mend the prototype, not the scenario."),
    ),
    (
        "scenario.blocked",
        tr_noop("Something a scenario uses can't be clicked: it is covered, cut off or out of sight."),
        tr_noop("Move what covers it, or make room for it."),
    ),
    (
        "scenario.none",
        tr_noop("No scenario checks that this flow works."),
        tr_noop("Write one: what a person sets out to do, step by step, and what should be true at the end."),
    ),
    (
        "scenario.unvisited",
        tr_noop("Some screens are in no scenario, so nothing checks them."),
        tr_noop("Add a scenario that goes there, or look at them yourself."),
    ),
    (
        "states.none",
        tr_noop("Nobody has said which states the screens have, so missing ones can't be found."),
        tr_noop("Declare where a screen can be empty, loading or wrong."),
    ),
    (
        "states.notDesigned",
        tr_noop("A state this screen is said to have isn't drawn."),
        tr_noop("Design it and link what shows it, or take the state off."),
    ),
    (
        "states.unreachable",
        tr_noop("A state is drawn, but nothing shows that anybody ever gets to it."),
        tr_noop("Make the interaction that leads there, or a scenario that shows it."),
    ),
    (
        "states.errorEmpty",
        tr_noop("This screen may fail or have nothing to show, and no such state is declared."),
        tr_noop("If that can happen, design the state. If it can't, accept the finding and say why."),
    ),
];

const LOOK: &str = tr_noop("Look at it where the background is at its worst, or put a plain colour behind the text.");

/// By reason (`figcraft_engine::check::reason`): why a contrast wasn't measured.
const UNMEASURED: [(&str, &str); 10] = [
    ("image", tr_noop("The contrast couldn't be measured because the text is on an image.")),
    ("gradient", tr_noop("The contrast couldn't be measured because the text is on a gradient.")),
    ("pattern", tr_noop("The contrast couldn't be measured because the text is on a pattern.")),
    ("textFill", tr_noop("The contrast couldn't be measured because the text itself isn't one plain colour.")),
    ("blend", tr_noop("The contrast couldn't be measured because a blend mode mixes the colours.")),
    ("mask", tr_noop("The contrast couldn't be measured because a mask is in the way.")),
    ("inFront", tr_noop("The contrast couldn't be measured because something lies in front of the text.")),
    ("stroke", tr_noop("The contrast couldn't be measured because the text is drawn by its outline alone.")),
    ("noFont", tr_noop("The contrast couldn't be measured because there is no font to draw the text with.")),
    ("background", tr_noop("The contrast couldn't be measured because what is behind the text isn't one plain colour.")),
];

/// What rule `rule` found, and what to do next; `None` for a rule this list doesn't know (another
/// module's, or a person's own label), whose message then shows as it is.
fn words(rule: &str, evidence: &str) -> Option<(&'static str, &'static str)> {
    if let Some(why) = figcraft_engine::check::reason(rule, evidence) {
        let what = UNMEASURED.iter().find(|(code, _)| *code == why).or(UNMEASURED.last())?.1;
        return Some((tr(what), tr(LOOK)));
    }
    RULES.iter().find(|(id, ..)| *id == rule).map(|(_, what, next)| (tr(what), tr(next)))
}

/// The two ratios of a contrast that is too low ("2.91:1, needs 4.5:1; …"): the one measured and
/// the one needed.
fn ratios(rule: &str, evidence: &str) -> Option<(String, String)> {
    let numbers = evidence.strip_prefix(|c: char| c.is_ascii_digit()).filter(|_| rule == "contrast.text")?;
    let first = evidence.len() - numbers.len();
    let (has, rest) = evidence.split_once(":1, needs ")?;
    let (need, _) = rest.split_once(":1")?;
    (first > 0 && [has, need].iter().all(|n| n.parse::<f64>().is_ok())).then(|| (has.to_string(), need.to_string()))
}

/// One finding in plain words with its details folded away. `key` tells it from the others when
/// its details are open.
pub(super) fn say(app: &mut FigApp, ui: &mut Ui, key: &str, rule: &str, [message, evidence, suggestion]: [&str; 3]) {
    let Some((what, next)) = words(rule, evidence) else {
        body(ui, message);
        part(ui, tr("What was measured"), evidence);
        part(ui, tr("What would help"), suggestion);
        return;
    };
    strong(ui, what);
    if let Some((has, need)) = ratios(rule, evidence) {
        quiet(ui, &trf("Contrast {has} to 1; it needs {need} to 1.", &[("has", &has), ("need", &need)]));
    }
    part(ui, tr("What to do next"), next);
    ui.add_space(2.0);
    let key = format!("details {key}");
    let open = app.ui.context.unfolded.contains(&key);
    if button(ui, if open { tr("Hide the details") } else { tr("Details") }) {
        if open {
            app.ui.context.unfolded.remove(&key);
        } else {
            app.ui.context.unfolded.insert(key);
        }
    }
    if open {
        if crate::i18n::current().is_some_and(|l| l.code != "en") {
            ui.add_space(2.0);
            quiet(ui, tr("The details are in English."));
        }
        part(ui, tr("Measured by the rule"), rule);
        part(ui, tr("What it says"), message);
        part(ui, tr("What was measured"), evidence);
        part(ui, tr("What would help"), suggestion);
    }
}

/// [`say`] for a result of the commands (`design.check`, `proto.check`, `proto.stress`).
pub(super) fn say_found(app: &mut FigApp, ui: &mut Ui, f: &Value) {
    let text = |key: &str| f[key].as_str().unwrap_or_default();
    let key = format!("{} {} {}", text("rule"), f["nodes"], text("subject"));
    say(app, ui, &key, text("rule"), [text("message"), text("evidence"), text("suggestion")]);
}

/// Every sentence of the two tables, for the test that they are in the catalogs.
#[cfg(test)]
pub(crate) fn sentences() -> Vec<&'static str> {
    RULES.iter().flat_map(|(_, what, next)| [*what, *next]).chain(UNMEASURED.iter().map(|(_, what)| *what)).collect()
}

#[cfg(test)]
mod tests {
    use super::{ratios, sentences, words};

    /// Every rule the engine has says what it found in plain words, without a command's name or a
    /// layer's in backticks: a new rule fails here until it does.
    #[test]
    fn every_rule_is_said_in_plain_words() {
        for rule in figcraft_engine::design::rules() {
            assert!(words(rule.id, "").is_some(), "no plain words for {}: add them to RULES and the catalogs", rule.id);
        }
        for text in sentences() {
            assert!(!["proto.", "design.", "`"].iter().any(|c| text.contains(c)), "{text:?} speaks in commands");
        }
    }

    #[test]
    fn why_a_contrast_wasnt_measured_is_said() {
        let what = |evidence: &str| words("contrast.unmeasured", evidence).unwrap().0;
        assert_eq!(what("`Photo` is behind the text and has an image fill"), "The contrast couldn't be measured because the text is on an image.");
        // A layer's name says nothing about the reason.
        assert!(what("`an image fill` holds a mask").contains("a mask"));
        assert!(what("something new").contains("isn't one plain colour"));
        // A stored contrast that can no longer be measured isn't called too low.
        let gone = words("contrast.text", "not measured, so not shown to pass: `Card` has a gradient fill").unwrap().0;
        assert!(gone.contains("a gradient"), "{gone}");
    }

    #[test]
    fn a_low_contrast_says_its_two_numbers() {
        let two = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(ratios("contrast.text", "2.91:1, needs 4.5:1; text #999999 on #FFFFFF, 14 px Regular"), two("2.91", "4.5"));
        assert_eq!(ratios("contrast.text", "not measured"), None);
        assert_eq!(ratios("target.small", "2.91:1, needs 4.5:1"), None);
    }
}

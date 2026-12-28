//! Every activator, layer and mode at exact moments. The controllers are made up.

use super::*;
use crate::controller::LayoutDocument;

const A: u32 = 0x1000;
const B: u32 = 0x2000;
const LB: u32 = 0x0100;
const RB: u32 = 0x0200;
const R3: u32 = 0x0080;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn engine(text: &str) -> Engine {
    let doc = LayoutDocument::parse(&format!("\"controller_mappings\" {{ {text} }}")).expect("a layout");
    let layout = Layout::read(&doc);
    assert!(layout.unknown.is_empty(), "{:?}", layout.unknown);
    Engine::new(Arc::new(layout), Rest::default())
}

/// One set with the A button (activators) and whatever else.
fn with_a(activators: &str) -> Engine {
    engine(&format!(
        r#""group" {{ "id" "0" "mode" "four_buttons" "inputs" {{ "button_a" {{ "activators" {{ {activators} }} }} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "button_diamond active" }} }}"#
    ))
}

fn act(kind: &str, key: &str, settings: &str) -> String {
    format!(r#""{kind}" {{ "bindings" {{ "binding" "key_press {key}" }} "settings" {{ {settings} }} }} "#)
}

fn pad(buttons: u32) -> Pad {
    Pad { buttons, ..Pad::default() }
}

/// The keys that are held after each step: (time, buttons).
fn keys(engine: &mut Engine, steps: &[(u64, u32)]) -> Vec<String> {
    steps.iter().map(|(at, buttons)| held(&engine.step(ms(*at), &pad(*buttons)))).collect()
}

fn held(frame: &Frame) -> String {
    let name = |k: &Key| match k {
        Key::Key(vk) => crate::controller::key_name(*vk),
        Key::Mouse(n) => format!("M{n}"),
    };
    frame.held.iter().map(name).collect::<Vec<_>>().join("+")
}

#[test]
fn a_plain_press_lasts_as_long_as_the_finger() {
    let mut e = with_a(&act("Full_Press", "E", ""));
    assert_eq!(keys(&mut e, &[(0, 0), (4, A), (500, A), (504, 0)]), ["", "E", "E", ""]);
}

#[test]
fn a_long_press_acts_at_its_time_and_the_plain_one_only_as_a_tap() {
    let both = act("Full_Press", "E", "") + &act("Long_Press", "F", r#""long_press_time" "300""#);
    let mut e = with_a(&both);
    assert_eq!(keys(&mut e, &[(0, A), (299, A), (300, A), (900, A), (901, 0)]), ["", "", "F", "F", ""]);
    // A tap: the plain press comes when the finger goes, and is as long as a tap.
    assert_eq!(keys(&mut e, &[(1000, A), (1100, A), (1101, 0), (1150, 0), (1151, 0)]), ["", "", "E", "E", ""]);
    // Without a time in the file it takes 450 ms.
    let mut e = with_a(&act("Long_Press", "F", ""));
    assert_eq!(keys(&mut e, &[(0, A), (449, A), (450, A)]), ["", "", "F"]);
}

#[test]
fn a_press_that_cannot_be_interrupted_does_not_wait() {
    let mut e = with_a(&(act("Full_Press", "E", r#""interruptable" "0""#) + &act("Long_Press", "F", r#""long_press_time" "300""#)));
    assert_eq!(keys(&mut e, &[(0, A), (300, A), (301, 0)]), ["E", "E+F", ""]);
}

#[test]
fn a_double_press_takes_the_place_of_the_plain_one() {
    let both = act("Full_Press", "E", "") + &act("Double_Press", "F", r#""double_tap_time" "200""#);
    let mut e = with_a(&both);
    // Held on the second press, it stays.
    assert_eq!(keys(&mut e, &[(0, A), (50, 0), (199, A), (900, A), (901, 0), (1200, 0)]), ["", "", "F", "F", "", ""]);
    // One press: E comes when the time for a second one is over, held or not.
    assert_eq!(keys(&mut e, &[(2000, A), (2199, A), (2200, A), (2300, A), (2301, 0)]), ["", "", "E", "E", ""]);
    assert_eq!(keys(&mut e, &[(3000, A), (3050, 0), (3199, 0), (3200, 0), (3249, 0), (3250, 0)]), ["", "", "", "E", "E", ""]);
    // Too late for a second press: two plain ones.
    assert_eq!(keys(&mut e, &[(4000, A), (4020, 0), (4201, A), (4260, A), (4401, A)]), ["", "", "E", "", "E"]);
}

#[test]
fn all_three_on_one_button() {
    let mut e = with_a(&(act("Full_Press", "E", "") + &act("Double_Press", "F", r#""double_tap_time" "150""#) + &act("Long_Press", "G", r#""long_press_time" "400""#)));
    assert_eq!(keys(&mut e, &[(0, A), (200, A), (400, A), (500, 0), (700, 0)]), ["", "", "G", "", ""]);
    assert_eq!(keys(&mut e, &[(1000, A), (1200, 0), (1249, 0), (1250, 0)]), ["", "E", "E", ""]);
    assert_eq!(keys(&mut e, &[(2000, A), (2040, 0), (2100, A), (2900, A), (2901, 0)]), ["", "", "F", "F", ""]);
}

#[test]
fn start_and_release_are_short() {
    let mut e = with_a(&(act("Start_Press", "E", "") + &act("release", "F", "")));
    assert_eq!(keys(&mut e, &[(0, A), (49, A), (50, A), (500, 0), (549, 0), (550, 0)]), ["E", "E", "", "F", "F", ""]);
    // A step that comes late still sends a short press once.
    let mut e = with_a(&act("Start_Press", "E", r#""delay_start" "10""#));
    assert_eq!(keys(&mut e, &[(0, A), (100, A), (104, A)]), ["", "E", ""]);
}

#[test]
fn a_release_that_can_be_interrupted_stays_quiet_after_a_long_press() {
    let mut e = with_a(&(act("Long_Press", "F", r#""long_press_time" "100""#) + &act("release", "E", r#""interruptable" "1""#)));
    assert_eq!(keys(&mut e, &[(0, A), (100, A), (120, 0), (124, 0)]), ["", "F", "", ""]);
    assert_eq!(keys(&mut e, &[(500, A), (520, 0)]), ["", "E"]);
}

#[test]
fn a_chord_needs_its_other_button() {
    // 1 is the left bumper in Steam's list; the mask of the newer editor has it at bit 3.
    for settings in [r#""chord_button" "1""#, r#""gyro_ratchet_button_mask" "8""#] {
        let mut e = with_a(&(act("Full_Press", "E", "") + &act("chord", "F", settings)));
        assert_eq!(keys(&mut e, &[(0, A), (4, 0), (10, LB), (20, LB | A), (30, A), (40, 0)]), ["E", "", "", "F", "", ""], "{settings}");
    }
    let mut any = with_a(&act("chord", "F", r#""gyro_ratchet_button_mask" "12""#));
    assert_eq!(keys(&mut any, &[(0, A | RB)]), ["F"]);
    let mut all = with_a(&act("chord", "F", r#""gyro_ratchet_button_mask" "12" "gyro_ratchet_button_requireany_or_all" "1""#));
    assert_eq!(keys(&mut all, &[(0, A | RB), (4, A | RB | LB)]), ["", "F"]);
}

#[test]
fn a_toggle_stays_until_the_next_press() {
    let mut e = with_a(&act("Full_Press", "E", r#""toggle" "1""#));
    assert_eq!(keys(&mut e, &[(0, A), (10, 0), (5000, 0), (5010, A), (5020, 0), (5030, A)]), ["E", "E", "E", "", "", "E"]);
    assert_eq!(e.release(), Frame::default());
    assert_eq!(keys(&mut e, &[(6000, 0)]), [""], "the end of the game lets go of it");
}

#[test]
fn turbo_repeats_at_its_interval_and_a_cycle_goes_on_with_it() {
    let mut e = with_a(&act("Full_Press", "E", r#""hold_repeats" "1" "repeat_rate" "100""#));
    assert_eq!(keys(&mut e, &[(0, A), (49, A), (50, A), (99, A), (100, A), (150, A), (200, A), (210, 0)]), ["E", "E", "", "", "E", "", "E", ""]);
    let cycle = r#""Full_Press" { "bindings" { "binding" "key_press 1" "binding" "key_press 2" "binding" "key_press 3" } "settings" { "cycle" "1" } }"#;
    let mut e = with_a(cycle);
    assert_eq!(keys(&mut e, &[(0, A), (10, 0), (20, A), (30, 0), (40, A), (50, 0), (60, A)]), ["1", "", "2", "", "3", "", "1"]);
    let mut e = with_a(&cycle.replace("\"cycle\" \"1\"", "\"cycle\" \"1\" \"hold_repeats\" \"1\" \"repeat_rate\" \"40\""));
    assert_eq!(keys(&mut e, &[(0, A), (40, A), (80, A), (120, A)]), ["1", "2", "3", "1"]);
}

#[test]
fn delays_move_the_press_and_stretch_its_end() {
    let mut e = with_a(&act("Full_Press", "E", r#""delay_start" "100""#));
    assert_eq!(keys(&mut e, &[(0, A), (30, 0), (99, 0), (100, 0), (129, 0), (130, 0)]), ["", "", "", "E", "E", ""], "as long as the finger, only later");
    let mut e = with_a(&act("Full_Press", "E", r#""delay_end" "150""#));
    assert_eq!(keys(&mut e, &[(0, A), (30, 0), (179, 0), (180, 0)]), ["E", "E", "E", ""]);
}

#[test]
fn all_bindings_of_an_activator_act_together_and_haptics_come_once() {
    let mut e = with_a(r#""Full_Press" { "bindings" { "binding" "key_press E" "binding" "mouse_button LEFT" "binding" "mouse_wheel SCROLL_UP" "binding" "xinput_button TRIGGER_LEFT" } "settings" { "haptic_intensity" "2" } }"#);
    let first = e.step(ms(0), &pad(A));
    assert_eq!((held(&first).as_str(), first.wheel, first.pad.triggers), ("E+M1", 1, [1.0, 0.0]));
    assert_eq!(first.haptics, [Haptic { source: Source::Diamond, strength: 2 }]);
    let next = e.step(ms(4), &pad(A));
    assert_eq!((held(&next).as_str(), next.wheel, next.haptics.len()), ("E+M1", 0, 0));
}

/// Set 1: A jumps, B aims (a layer), RB opens the menu (set 2). The layer gives A another key.
fn layers() -> Engine {
    engine(r#""actions" { "Play" { "title" "Play" } "Menu" { "title" "Menu" } } "action_layers" { "Aim" { "title" "Aim" "parent_set_name" "Play" } }
        "group" { "id" "0" "mode" "four_buttons" "inputs" {
            "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press SPACE" } } } }
            "button_b" { "activators" { "Long_Press" { "bindings" { "binding" "controller_action hold_layer 3 0 0" } "settings" { "long_press_time" "100" } } } }
            "button_x" { "activators" { "Full_Press" { "bindings" { "binding" "key_press R" } } } } } }
        "group" { "id" "1" "mode" "switches" "inputs" { "right_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action CHANGE_PRESET 2 1 1" } } } }
            "left_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action add_layer 3 0 0" } } } }
            "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action remove_layer 3 0 0" } } } } } }
        "group" { "id" "2" "mode" "switches" "inputs" { "right_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action CHANGE_PRESET 1 1 1" } } } } } }
        "group" { "id" "3" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press E" } } } }
            "button_b" { "activators" { "Full_Press" { "bindings" { "binding" "key_press F" } } } } } "settings" { "layer" "1" } }
        "group" { "id" "4" "mode" "joystick_move" "settings" { "output_joystick" "1" } }
        "preset" { "id" "0" "name" "Play" "group_source_bindings" { "0" "button_diamond active" "1" "switch active" } }
        "preset" { "id" "1" "name" "Menu" "group_source_bindings" { "2" "switch active" "4" "joystick active" } }
        "preset" { "id" "2" "name" "Aim" "group_source_bindings" { "3" "button_diamond active" } }"#)
}

const X: u32 = 0x4000;
const BACK: u32 = 0x0020;

#[test]
fn a_held_layer_lasts_as_long_as_its_button_and_lets_go_of_its_keys() {
    let mut e = layers();
    assert_eq!(keys(&mut e, &[(0, A), (4, 0), (10, B), (109, B)]), ["Space", "", "", ""]);
    assert_eq!(keys(&mut e, &[(110, B)]), [""], "B means F in the layer, but it was down already");
    assert_eq!(e.sets().1, [2]);
    assert_eq!(keys(&mut e, &[(120, B | A), (130, B | A | X), (140, B | A)]), ["E", "E+R", "E"], "what the layer does not name stays");
    // B up: the layer goes, with the key that A holds. A has to come up before it jumps again.
    assert_eq!(keys(&mut e, &[(150, A), (160, A), (170, 0), (180, A)]), ["", "", "", "Space"]);
    assert_eq!(e.sets().1, [0; 0]);
}

#[test]
fn a_layer_can_stay_and_be_taken_away() {
    let mut e = layers();
    assert_eq!(keys(&mut e, &[(0, LB), (4, 0), (10, A), (14, A | BACK), (18, A), (20, 0), (24, A)]), ["", "", "E", "", "", "", "Space"]);
}

#[test]
fn a_button_that_changes_the_set_does_not_change_it_back_at_once() {
    let mut e = layers();
    keys(&mut e, &[(0, LB), (4, 0), (10, RB), (14, RB), (18, RB)]);
    assert_eq!(e.sets(), (1, &[][..]), "a new set takes the layers with it");
    // A stick that is pushed over goes on in the new set.
    let frame = e.step(ms(20), &Pad { buttons: RB, left: [0.0, 1.0], ..Pad::default() });
    assert_eq!(frame.pad.right, [0.0, 1.0]);
    keys(&mut e, &[(30, 0), (40, RB)]);
    assert_eq!(e.sets().0, 0);
}

#[test]
fn a_mode_shift_lasts_while_its_button_is_down() {
    let mut e = engine(r#""group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press E" } } } } } }
        "group" { "id" "1" "mode" "switches" "inputs" { "left_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "mode_shift button_diamond 2" "binding" "key_press Q" } } } } } }
        "group" { "id" "2" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press 1" } } } } } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" "1" "switch active" "2" "button_diamond active modeshift" } }"#);
    assert_eq!(keys(&mut e, &[(0, A), (4, 0), (8, LB), (12, LB | A), (16, A), (20, 0), (24, A)]), ["E", "", "Q", "1+Q", "", "", "E"]);
}

/// LB holds a layer, or in the last one a stick click shifts its own stick: each works at the second press as at the first.
#[test]
fn a_hold_works_again_after_it_took_its_own_button_away() {
    let with_layer = |settings: &str, inputs: &str| engine(&format!(
        r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} }}
        "group" {{ "id" "0" "mode" "switches" "inputs" {{ {} {} }} }}
        "group" {{ "id" "1" "mode" "switches" "inputs" {{ {inputs} }} "settings" {{ {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "switch active" }} }}
        "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "switch active" }} }}"#,
        input("left_bumper", "controller_action hold_layer 2 0 0"), input("right_bumper", "key_press R")));
    let layers = |e: &mut Engine, steps: &[(u64, u32)]| steps.iter().map(|(at, b)| { e.step(ms(*at), &pad(*b)); e.sets().1.len() }).collect::<Vec<_>>();
    let twice = [(0, LB), (4, LB), (20, 0), (24, 0), (40, LB), (44, LB), (60, 0)];
    let mut e = with_layer("", &input("right_bumper", "key_press F"));
    assert_eq!(layers(&mut e, &twice), [1, 1, 0, 0, 1, 1, 0], "the layer has other buttons in place of all of them");
    let mut e = with_layer(r#""layer" "1""#, &input("left_bumper", "key_press F"));
    assert_eq!(layers(&mut e, &twice), [1, 1, 0, 0, 1, 1, 0], "the layer gives the button another command");
    let mut e = with_layer("", &input("right_bumper", "controller_action remove_layer 2 0 0"));
    assert_eq!(layers(&mut e, &[(0, LB), (10, LB | RB), (20, LB), (30, 0), (40, LB), (50, 0)]), [1, 0, 0, 0, 1, 0], "another button takes the layer away first");

    // A second layer brings the button back while it still holds the first one: its end counts all the same.
    let mut e = engine(&format!(r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} "Drive" {{ }} }}
        "group" {{ "id" "0" "mode" "switches" "inputs" {{ {} }} }} "group" {{ "id" "1" "mode" "switches" "inputs" {{ {} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "switch active" }} }}
        "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "switch active" }} }}
        "preset" {{ "id" "2" "name" "Drive" "group_source_bindings" {{ "0" "switch active" }} }}"#,
        input("left_bumper", "controller_action hold_layer 2 0 0"), input("right_bumper", "controller_action add_layer 3 0 0")));
    keys(&mut e, &[(0, LB), (10, LB | RB), (20, LB), (30, 0)]);
    assert_eq!(e.sets().1, [2]);

    // Pressed again before the late end of its hold, LB is nobody's button for a while. Its key must not come with the set.
    let late = r#""left_bumper" { "activators" { "Soft_Press" { "bindings" { "binding" "key_press L" } }
        "Long_Press" { "bindings" { "binding" "controller_action hold_layer 2 0 0" } "settings" { "long_press_time" "100" "delay_end" "40" } } } }"#;
    let mut e = engine(&format!(r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} "Drive" {{ }} }}
        "group" {{ "id" "0" "mode" "switches" "inputs" {{ {late} }} }} "group" {{ "id" "1" "mode" "switches" "inputs" {{ {} {} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "switch active" }} }}
        "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "switch active" }} }}
        "preset" {{ "id" "2" "name" "Drive" "group_source_bindings" {{ "1" "switch active" }} }}"#,
        input("right_bumper", "controller_action add_layer 3 0 0"), input("button_menu", "controller_action remove_layer 3 0 0")));
    let seen = keys(&mut e, &[(0, LB), (100, LB), (110, LB | RB), (120, 0), (130, LB), (170, LB), (200, 0), (300, BACK), (310, 0), (320, LB)]);
    assert_eq!(seen, ["L", "", "", "", "", "", "", "", "", "L"]);

    let mut e = engine(&format!(r#""group" {{ "id" "0" "mode" "joystick_move" "inputs" {{ {} }} }} "group" {{ "id" "1" "mode" "joystick_mouse" }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" "1" "right_joystick active modeshift" }} }}"#,
        input("click", "mode_shift right_joystick 1")));
    let mouse = [0, R3, R3, 0, 0, R3, R3, 0].iter().enumerate().map(|(n, b)| e.step(ms(n as u64 * 20), &Pad { buttons: *b, right: [1.0, 0.0], ..Pad::default() }).mouse[0] > 0.0);
    assert_eq!(mouse.collect::<Vec<_>>(), [false, true, true, false, false, true, true, false]);

    // A soft press with a threshold of its own begins before the trigger counts as pulled.
    let soft = r#""edge" { "activators" { "Soft_Press" { "bindings" { "binding" "controller_action hold_layer 2 0 0" } "settings" { "activation_threshold" "1000" } } } }"#;
    let mut e = engine(&format!(r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} }}
        "group" {{ "id" "0" "mode" "trigger" "inputs" {{ {soft} }} }} "group" {{ "id" "1" "mode" "trigger" }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "left_trigger active" }} }}
        "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "left_trigger active" }} }}"#));
    let pulled = [0.1, 0.0, 0.0, 0.1, 0.0].iter().enumerate().map(|(n, v)| { e.step(ms(n as u64 * 20), &Pad { triggers: [*v, 0.0], ..Pad::default() }); e.sets().1.len() });
    assert_eq!(pulled.collect::<Vec<_>>(), [1, 0, 0, 1, 0]);
}

/// A swipe has no button that comes up, so its machine never saw a new press.
#[test]
fn a_swipe_that_holds_a_layer_or_shifts_its_stick_works_each_time() {
    for command in ["controller_action hold_layer 2 0 0", "mode_shift right_joystick 1"] {
        let mut e = engine(&format!(r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} }}
            "group" {{ "id" "0" "mode" "2dscroll" "inputs" {{ {} }} }} "group" {{ "id" "1" "mode" "joystick_mouse" }}
            "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" "1" "right_joystick active modeshift" }} }}
            "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "right_joystick active" }} }}"#, input("dpad_north", command)));
        let mut swipe = |from: u64| {
            let steps = [(4, 0.0), (8, 0.4), (12, 0.8), (22, 0.8), (222, 0.0), (422, 0.0)];
            steps.map(|(at, y)| e.step(ms(from + at), &Pad { right: [0.0, y], ..Pad::default() }).mouse[1] != 0.0)
        };
        let first = swipe(0);
        assert!(first.contains(&true) && !first[5], "{command}: {first:?}");
        assert_eq!([swipe(500), swipe(1000)], [first; 2], "{command}");
    }
}

#[test]
fn a_layer_or_mode_shift_of_two_buttons_lasts_until_both_are_up() {
    for command in ["controller_action hold_layer 2 0 0", "mode_shift right_joystick 1"] {
        let mut e = engine(&format!(r#""actions" {{ "Default" {{ }} }} "action_layers" {{ "Aim" {{ }} }}
            "group" {{ "id" "0" "mode" "switches" "inputs" {{ {} {} }} }} "group" {{ "id" "1" "mode" "joystick_mouse" }} "group" {{ "id" "2" "mode" "joystick_move" }}
            "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "switch active" "2" "right_joystick active" "1" "right_joystick active modeshift" }} }}
            "preset" {{ "id" "1" "name" "Aim" "group_source_bindings" {{ "1" "right_joystick active" }} }}"#, input("left_bumper", command), input("right_bumper", command)));
        let steps = [0, LB, LB | RB, RB, RB, 0, 0, RB, LB | RB, RB, LB, 0];
        let mouse = steps.iter().enumerate().map(|(n, b)| e.step(ms(n as u64 * 10), &Pad { buttons: *b, right: [1.0, 0.0], ..Pad::default() }).mouse[0] > 0.0);
        assert_eq!(mouse.collect::<Vec<_>>(), steps.map(|b| b != 0), "{command}");
    }
}

#[test]
fn a_button_that_is_down_after_a_break_waits_for_its_next_press() {
    let mut e = with_a(&act("Full_Press", "E", ""));
    // It went down before the break, or during it when nobody read the controller.
    for before in [A, 0] {
        assert_eq!(keys(&mut e, &[(0, before)]), [if before == A { "E" } else { "" }]);
        assert_eq!(e.release(), Frame::default());
        e.release();
        assert_eq!(keys(&mut e, &[(10, A), (20, A), (30, 0), (40, A), (50, 0)]), ["", "", "", "E", ""]);
    }
    // A stick that is pushed over goes on.
    let mut e = single("joystick", "dpad", &wasd(), "");
    e.release();
    assert_eq!(held(&e.step(ms(0), &left(0.0, 1.0))), "W");
}

#[test]
fn a_command_that_is_always_on_waits_for_no_button() {
    let mut e = engine(&format!(r#""actions" {{ "Play" {{ }} "Menu" {{ }} }} "group" {{ "id" "0" "mode" "switches" "inputs" {{ {} {} }} }} "group" {{ "id" "1" "mode" "switches" "inputs" {{ {} }} }}
        "preset" {{ "id" "0" "name" "Play" "group_source_bindings" {{ "0" "switch active" }} }} "preset" {{ "id" "1" "name" "Menu" "group_source_bindings" {{ "1" "switch active" }} }}"#,
        input("always_on_action", "key_press W"), input("left_bumper", "controller_action CHANGE_PRESET 2 1 1"), input("always_on_action", "key_press S")));
    assert_eq!(keys(&mut e, &[(0, 0), (4, 0), (1000, LB), (1004, LB), (1008, 0)]), ["W", "W", "", "S", "S"]);
}

/// One group on one source.
fn single(source: &str, mode: &str, inputs: &str, settings: &str) -> Engine {
    engine(&format!(
        r#""group" {{ "id" "0" "mode" "{mode}" "inputs" {{ {inputs} }} "settings" {{ {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "{source} active" }} }}"#
    ))
}

fn input(name: &str, command: &str) -> String {
    format!(r#""{name}" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "{command}" }} }} }} }} "#)
}

const WASD: [(&str, &str); 4] = [("dpad_north", "key_press W"), ("dpad_east", "key_press D"), ("dpad_south", "key_press S"), ("dpad_west", "key_press A")];

fn wasd() -> String {
    WASD.iter().map(|(name, command)| input(name, command)).collect()
}

fn left(x: f32, y: f32) -> Pad {
    Pad { left: [x, y], ..Pad::default() }
}

/// A direction of the stick, in degrees from the top.
fn at(degrees: f32, far: f32) -> Pad {
    let (sin, cos) = degrees.to_radians().sin_cos();
    left(sin * far, cos * far)
}

#[test]
fn a_stick_as_a_direction_pad_has_its_four_layouts() {
    let mut e = single("joystick", "dpad", &wasd(), "");
    let ways = |e: &mut Engine, list: &[f32]| list.iter().enumerate().map(|(n, d)| held(&e.step(ms(n as u64), &at(*d, 0.9)))).collect::<Vec<_>>();
    assert_eq!(ways(&mut e, &[0.0, 20.0, 25.0, 45.0, 70.0, 180.0, -90.0]), ["W", "W", "D+W", "D+W", "D", "S", "A"], "half of the way round belongs to two keys");
    assert_eq!(held(&e.step(ms(20), &at(0.0, 0.2))), "", "inside the dead zone");
    let mut e = single("joystick", "dpad", &wasd(), r#""layout" "0" "deadzone" "3276""#);
    assert_eq!(ways(&mut e, &[0.0, 44.0, 46.0, 180.0]), ["W", "W", "D", "S"], "one key at a time");
    let mut e = single("joystick", "dpad", &wasd(), r#""layout" "3" "deadzone" "16384""#);
    assert_eq!(ways(&mut e, &[0.0, 30.0, 45.0, 60.0]), ["W", "W", "D+W", "D"], "a square of nine fields");
    // Pulses: a third of the way over a key is down for a part of the time only.
    let mut e = single("joystick", "dpad", &wasd(), r#""layout" "2" "analog_emulation_period" "40" "analog_emulation_duty_cycle_pct" "50""#);
    let down = (0..200).filter(|n| held(&e.step(ms(*n * 2), &at(0.0, 0.5))) == "W").count();
    assert!((40..160).contains(&down), "{down} of 200");
    assert_eq!(held(&e.step(ms(1000), &at(0.0, 1.0))), "W");
}

#[test]
fn the_outer_ring_and_its_opposite() {
    let ring = input("edge", "key_press LEFT_SHIFT") + &input("click", "key_press C");
    let mut e = single("joystick", "joystick_move", &ring, r#""edge_binding_radius" "26214""#);
    assert_eq!(held(&e.step(ms(0), &at(10.0, 0.79))), "");
    assert_eq!(held(&e.step(ms(4), &at(10.0, 0.81))), "Left Shift");
    let mut e = single("joystick", "joystick_move", &ring, r#""edge_binding_radius" "26214" "edge_binding_invert" "1""#);
    assert_eq!(held(&e.step(ms(0), &at(10.0, 0.6))), "Left Shift");
    assert_eq!(held(&e.step(ms(4), &Pad::default())), "", "a stick at rest does not sneak");
    assert_eq!(held(&e.step(ms(8), &pad(0x40))), "C");
}

#[test]
fn dead_zones_curves_and_the_other_stick() {
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
    let mut e = single("joystick", "joystick_move", "", r#""deadzone_enable_type" "0""#);
    assert!(near(e.step(ms(0), &left(0.1, 0.5)).pad.left, [0.1, 0.5]), "a file without a dead zone gives the game the stick as it is");
    let mut e = single("joystick", "joystick_move", "", r#""output_joystick" "1" "deadzone_inner_radius" "6553" "deadzone_outer_radius" "26214" "curve_exponent" "5" "custom_curve_exponent" "200""#);
    let frame = e.step(ms(0), &left(0.0, 0.5));
    assert!(near(frame.pad.right, [0.0, 0.25]) && frame.pad.left == [0.0; 2], "{:?}", frame.pad);
    assert_eq!(e.step(ms(4), &left(0.0, 0.19)).pad.right, [0.0; 2]);
    assert!(near(e.step(ms(8), &left(0.0, 0.85)).pad.right, [0.0, 1.0]));
    let mut cross = single("joystick", "joystick_move", "", r#""deadzone_shape" "0" "deadzone_inner_radius" "6553""#);
    assert_eq!(cross.step(ms(0), &left(0.15, 0.9)).pad.left[0], 0.0, "a cross keeps the way straight");
    let mut lifted = single("joystick", "joystick_move", "", r#""deadzone_enable_type" "0" "anti_deadzone" "8192""#);
    assert!(lifted.step(ms(0), &left(0.0, 0.02)).pad.left[1] > 0.25);
    let mut right = single("right_joystick", "joystick_move", "", "");
    assert_eq!(right.step(ms(0), &Pad { right: [1.0, 0.0], ..Pad::default() }).pad.right, [1.0, 0.0], "each stick moves its own");
}

/// A worn stick stays quiet although the layout says nothing of it, in a layout of Steam and in one of an older Aurora.
#[test]
fn a_layout_that_names_no_dead_zone_leaves_it_to_the_player() {
    let sticks = r#""group" { "id" "0" "mode" "joystick_move" } "group" { "id" "1" "mode" "joystick_move" "settings" { "output_joystick" "1" } }
        "group" { "id" "2" "mode" "trigger" "settings" { "output_trigger" "1" } } "group" { "id" "3" "mode" "trigger" "settings" { "output_trigger" "2" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "joystick active" "1" "right_joystick active" "2" "left_trigger active" "3" "right_trigger active" } }"#;
    for text in [sticks, r#""aurora_bindings" { "A" "pad B" }"#] {
        let doc = LayoutDocument::parse(&format!("\"controller_mappings\" {{ {text} }}")).unwrap();
        let mut e = Engine::new(Arc::new(Layout::read(&doc)), Rest { left: 0.25, right: 0.1, trigger: 0.2 });
        let worn = e.step(ms(0), &Pad { left: [0.2, 0.0], right: [0.0, -0.05], triggers: [0.15, 0.2], ..Pad::default() }).pad;
        assert_eq!(worn, Virtual::default(), "{text}");
        let moved = e.step(ms(4), &Pad { left: [0.625, 0.0], right: [0.0, -1.0], triggers: [0.6, 1.0], ..Pad::default() }).pad;
        let of = [moved.left[0], moved.right[1], moved.triggers[0], moved.triggers[1]];
        assert!(of.iter().zip([0.5, -1.0, 0.5, 1.0]).all(|(a, b)| (a - b).abs() < 0.001), "{text}: {of:?}");
    }
    let mut e = single("left_trigger", "trigger", "", r#""output_trigger" "1" "deadzone_inner_radius" "0""#);
    assert_eq!(e.step(ms(0), &Pad { triggers: [0.05, 0.0], ..Pad::default() }).pad.triggers, [0.05, 0.0], "the layout has the last word");
}

#[test]
fn a_number_out_of_every_range_counts_as_none() {
    for number in ["1e38", "-1e38", "inf", "nan"] {
        let mut e = single("right_joystick", "joystick_mouse", "", &format!(r#""sensitivity" "{number}""#));
        let sum: f32 = (0..=10).map(|n| e.step(ms(n * 4), &Pad { right: [1.0, 0.0], ..Pad::default() }).mouse[0]).sum();
        assert!((sum - 60.0).abs() < 0.1, "{number}: {sum}");
    }
}

#[test]
fn a_stick_as_a_mouse_moves_by_time_not_by_steps() {
    let moved = |every: u64| {
        let mut e = single("right_joystick", "joystick_mouse", "", r#""sensitivity" "200""#);
        (0..=1000 / every).fold([0.0f32; 2], |sum, n| {
            let frame = e.step(ms(n * every), &Pad { right: [1.0, 0.0], ..Pad::default() });
            [sum[0] + frame.mouse[0], sum[1] + frame.mouse[1]]
        })
    };
    let (slow, fast) = (moved(20), moved(2));
    assert!((slow[0] - fast[0]).abs() < 1.0 && (fast[0] - 3000.0).abs() < 5.0, "{slow:?} {fast:?}");
    let mut e = single("right_joystick", "joystick_mouse", "", "");
    e.step(ms(0), &Pad::default());
    let jump = e.step(ms(60_000), &Pad { right: [1.0, 0.0], ..Pad::default() });
    assert!(jump.mouse[0] <= 151.0, "a minute of sleep is not a minute of motion: {:?}", jump.mouse);
}

#[test]
fn both_stages_of_a_trigger_and_its_styles() {
    let stages = input("edge", "mouse_button RIGHT") + &input("click", "mouse_button LEFT");
    let pull = |v: f32| Pad { triggers: [0.0, v], ..Pad::default() };
    let run = |settings: &str, list: &[(u64, f32)]| {
        let mut e = single("right_trigger", "trigger", &stages, settings);
        list.iter().map(|(at, v)| held(&e.step(ms(*at), &pull(*v)))).collect::<Vec<_>>()
    };
    assert_eq!(run(r#""edge_binding_radius" "9830""#, &[(0, 0.29), (4, 0.31), (8, 0.9), (12, 0.5), (16, 0.1)]), ["", "M2", "M1+M2", "M2", ""]);
    assert_eq!(run(r#""adaptive_threshold" "1""#, &[(0, 0.5), (4, 0.4), (8, 0.42), (12, 0.5), (16, 0.0)]), ["M2", "", "", "M2", ""], "a hair trigger fires again without a full way back");
    assert_eq!(run(r#""adaptive_threshold" "3""#, &[(0, 0.4), (60, 1.0), (300, 1.0), (304, 0.0)]), ["", "M1", "M1", ""], "from the hip: only the full pull");
    assert_eq!(run(r#""adaptive_threshold" "3""#, &[(0, 0.4), (150, 0.4), (200, 1.0)]), ["", "M2", "M1+M2"]);
    assert_eq!(run(r#""adaptive_threshold" "5""#, &[(0, 0.4), (150, 0.4), (200, 1.0)]), ["", "M2", "M2"], "one of the two, never both");
    let mut e = single("left_trigger", "trigger", "", r#""output_trigger" "2" "deadzone_inner_radius" "0""#);
    assert_eq!(e.step(ms(0), &Pad { triggers: [0.5, 0.0], ..Pad::default() }).pad.triggers, [0.0, 0.5]);
}

#[test]
fn a_soft_press_has_a_threshold_and_an_analog_one_a_range() {
    let soft = r#""edge" { "activators" { "Soft_Press" { "bindings" { "binding" "key_press E" } "settings" { "activation_threshold" "16384" } } } }"#;
    let mut e = single("right_trigger", "trigger", soft, "");
    let pull = |v: f32| Pad { triggers: [0.0, v], ..Pad::default() };
    assert_eq!([0.49, 0.51, 0.49].map(|v| held(&e.step(ms((v * 100.0) as u64), &pull(v)))), ["", "E", ""]);
    let analog = r#""dpad_north" { "activators" { "analog" { "bindings" { "binding" "xinput_button LSTICK_UP" } "settings" { "activator_output_axis" "8" "deadzone_outer_radius" "16384" } } } }"#;
    let mut e = single("joystick", "dpad", analog, "");
    let frame = e.step(ms(0), &left(0.0, 0.25));
    assert!((frame.pad.right[1] - 0.5).abs() < 0.01 && frame.pad.left == [0.0; 2], "{:?}", frame.pad);
    let unnamed = r#""edge" { "activators" { "analog" { "bindings" { "binding" "xinput_button A" } } } }"#;
    let frame = single("right_trigger", "trigger", unnamed, "").step(ms(0), &pull(0.6)).pad;
    assert_eq!((frame.buttons, frame.triggers), (0, [0.6, 0.0]), "without an axis it is the left trigger, not the command from before");
}

fn finger(x: f32, y: f32) -> Pad {
    Pad { pads: [None, Some([x, y]), None], ..Pad::default() }
}

#[test]
fn a_trackpad_as_a_mouse_rolls_on_and_stops() {
    let mut e = single("right_trackpad", "absolute_mouse", &input("click", "mouse_button LEFT"), "");
    e.step(ms(0), &finger(-0.5, 0.0));
    let swipe: f32 = (1..=25).map(|n| e.step(ms(n * 4), &finger(-0.5 + n as f32 * 0.04, 0.0)).mouse[0]).sum();
    assert!((swipe - 500.0).abs() < 1.0, "half a pad is 500 pixels: {swipe}");
    let roll: f32 = (26..1000).map(|n| e.step(ms(n * 4), &Pad::default()).mouse[0]).sum();
    assert!(roll > 100.0, "{roll}");
    assert_eq!(e.step(ms(4004), &Pad::default()).mouse, [0.0; 2]);
    assert_eq!(held(&e.step(ms(4008), &Pad { buttons: button::RIGHT_PAD, ..finger(0.0, 0.0) })), "M1");
    let mut e = single("right_trackpad", "absolute_mouse", "", r#""trackball" "0""#);
    (0..10).for_each(|n| drop(e.step(ms(n * 4), &finger(n as f32 * 0.05, 0.0))));
    assert_eq!(e.step(ms(40), &Pad::default()).mouse, [0.0; 2]);
}

#[test]
fn a_wheel_counts_notches_and_a_swipe_directions() {
    let wheel = input("scroll_clockwise", "mouse_wheel SCROLL_DOWN") + &input("scroll_counterclockwise", "mouse_wheel SCROLL_UP");
    // 135 of 180 leaves 45 degrees for a notch.
    let mut e = single("left_trackpad", "scrollwheel", &wheel, r#""scroll_angle" "135""#);
    let turn = |e: &mut Engine, from: i32, to: i32| {
        let way = if to > from { 1 } else { -1 };
        (0..=(to - from).abs()).map(|n| {
            let (sin, cos) = ((from + n * way) as f32).to_radians().sin_cos();
            e.step(ms(n as u64), &Pad { pads: [Some([sin * 0.8, cos * 0.8]), None, None], ..Pad::default() }).wheel
        }).sum::<i32>()
    };
    assert_eq!(turn(&mut e, 0, 271), -6);
    e.step(ms(500), &Pad::default());
    assert_eq!(turn(&mut e, 90, -5), 2);
    let ways: String = [("dpad_east", "key_press RIGHT_ARROW"), ("dpad_west", "key_press LEFT_ARROW")].iter().map(|(n, c)| input(n, c)).collect();
    let mut e = single("right_trackpad", "2dscroll", &ways, "");
    let presses: Vec<String> = [-0.5, -0.3, -0.1, 0.1].iter().enumerate().map(|(n, x)| held(&e.step(ms(n as u64 * 60), &finger(*x, 0.0)))).collect();
    assert_eq!(presses, ["", "", "Right", ""]);
}

fn gyro(rates: [f32; 3], buttons: u32) -> Pad {
    Pad { gyro: Some(rates), buttons, ..Pad::default() }
}

fn swing(e: &mut Engine, pad: &Pad) -> [f32; 2] {
    let start = e.now.map_or(0, |n| n.as_millis() as u64 + 4);
    (0..=250).fold([0.0; 2], |sum: [f32; 2], n| {
        let frame = e.step(ms(start + n * 4), pad);
        [sum[0] + frame.mouse[0], sum[1] + frame.mouse[1]]
    })
}

#[test]
fn the_gyro_turns_the_camera_by_real_degrees() {
    // 90 degrees to the right in a second, at 7200 pixels for a full turn.
    let mut e = single("gyro", "gyro_to_mouse", "", r#""flickstick_rotation_sensitivity" "7200""#);
    let right = swing(&mut e, &gyro([0.0, -90.0, 0.0], 0));
    assert!((right[0] - 1800.0).abs() < 10.0 && right[1] == 0.0, "{right:?}");
    let up = swing(&mut e, &gyro([90.0, 0.0, 0.0], 0));
    assert!((up[1] + 1800.0).abs() < 10.0, "{up:?}");
    let mut e = single("gyro", "gyro_to_mouse", "", r#""flickstick_rotation_sensitivity" "7200" "gyro_natural_sensitivity" "300" "gyro_speed_deadzone" "100" "gyro_to_2d_conversion_style" "0""#);
    assert!((swing(&mut e, &gyro([0.0, -90.0, 0.0], 0))[0] - 5400.0).abs() < 30.0);
    assert_eq!(swing(&mut e, &gyro([0.0, -0.9, 0.0], 0)), [0.0; 2], "slower than a degree a second");
    assert_eq!(swing(&mut e, &gyro([0.0, 0.0, 90.0], 0)), [0.0; 2], "a lean is no turn in this style");
    let mut e = single("gyro", "gyro_to_mouse", "", r#""flickstick_rotation_sensitivity" "7200" "gyro_vertical_horizontal_ratio" "250""#);
    assert!((swing(&mut e, &gyro([0.0, -90.0, 0.0], 0))[0] - 1350.0).abs() < 10.0, "a quarter less to the side");
}

#[test]
fn the_gyro_waits_for_its_button() {
    let on = |settings: &str, buttons: u32| {
        let mut e = single("gyro", "gyro_to_mouse", "", settings);
        swing(&mut e, &gyro([0.0, -90.0, 0.0], buttons))[0] > 0.0
    };
    assert!(!on(r#""gyro_ratchet_button_mask" "8""#, 0) && on(r#""gyro_ratchet_button_mask" "8""#, LB), "hold to turn");
    assert!(on(r#""gyro_ratchet_button_mask" "67108864" "gyro_button_invert" "0""#, 0) && !on(r#""gyro_ratchet_button_mask" "67108864" "gyro_button_invert" "0""#, R3), "hold to stop");
    assert!(!on(r#""gyro_button" "6""#, 0) && on(r#""gyro_button" "6""#, LB), "the older list of buttons");
    let mut e = single("gyro", "gyro_to_mouse", "", r#""gyro_button" "6" "gyro_button_invert" "2""#);
    let spin = |e: &mut Engine, buttons| swing(e, &gyro([0.0, -90.0, 0.0], buttons))[0] > 0.0;
    assert_eq!([0, LB, 0, LB].map(|b| spin(&mut e, b)), [false, true, true, false], "a switch");
}

#[test]
fn a_gyro_button_that_nobody_reads_does_not_leave_the_camera_turning() {
    let doc = LayoutDocument::parse(r#""controller_mappings" { "group" { "id" "0" "mode" "gyro_to_mouse" "settings" { "gyro_button" "22" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "gyro active" } } }"#).unwrap();
    let layout = Layout::read(&doc);
    assert_eq!(layout.unknown.iter().map(String::as_str).collect::<Vec<_>>(), ["gyro_button 22"]);
    assert_eq!(swing(&mut Engine::new(Arc::new(layout), Rest::default()), &gyro([0.0, -90.0, 0.0], 0)), [0.0; 2]);
}

#[test]
fn player_space_turns_around_the_ground() {
    let mut e = single("gyro", "gyro_to_mouse", "", r#""flickstick_rotation_sensitivity" "7200" "gyro_to_2d_conversion_style" "4""#);
    // The controller stands upright: what looks like a lean to it is a turn for the player.
    let upright = Pad { accel: Some([0.0, 0.0, 9.8]), ..gyro([0.0, 0.0, -90.0], 0) };
    assert!((swing(&mut e, &upright)[0] - 1800.0).abs() < 20.0);
}

#[test]
fn a_gyro_pushes_a_stick_by_speed_or_by_lean() {
    let mut e = single("gyro", "gyro_to_joystick", "", r#""gyro_speed_to_joystick_max" "1800" "gyro_to_joystick_out_min" "200""#);
    let frame = e.step(ms(0), &gyro([0.0, -90.0, 0.0], 0));
    assert!((frame.pad.right[0] - 0.6).abs() < 0.01, "{:?}", frame.pad);
    let mut e = single("gyro", "gyro_to_joystick_deflection", "", r#""gyro_deflection_to_joystick_max" "45""#);
    let last = (0..=125).map(|n| e.step(ms(n * 4), &gyro([0.0, -45.0, 0.0], 0))).last().unwrap();
    assert!((last.pad.left[0] - 0.5).abs() < 0.02, "{:?}", last.pad);
}

#[test]
fn a_flick_turns_to_where_the_stick_points_and_a_sweep_goes_on() {
    let mut e = single("right_joystick", "flickstick", "", r#""flickstick_rotation_sensitivity" "3600""#);
    let push = |degrees: f32| { let p = at(degrees, 1.0); Pad { right: p.left, ..Pad::default() } };
    e.step(ms(0), &Pad::default());
    let sum: f32 = (1..60).map(|n| e.step(ms(n * 4), &push(90.0)).mouse[0]).sum();
    assert!((sum - 900.0).abs() < 1.0, "{sum}");
    let sweep: f32 = (0..=30).map(|n| e.step(ms(300 + n * 4), &push(90.0 + n as f32)).mouse[0]).sum();
    assert!((sweep - 300.0).abs() < 1.0, "{sweep}");
    let mut e = single("right_joystick", "flickstick", "", r#""flickstick_rotation_sensitivity" "3600" "flickstick_snap_mode" "2""#);
    let sum: f32 = (0..60).map(|n| e.step(ms(n * 4), &push(100.0)).mouse[0]).sum();
    assert!((sum - 900.0).abs() < 1.0, "it snaps to a quarter: {sum}");
}

#[test]
fn a_radial_menu_sends_the_item_under_the_stick() {
    let items: String = (0..=4).map(|n| input(&format!("touch_menu_button_{n}"), &format!("key_press {n}, Item {n}"))).collect();
    let click = |x: f32, y: f32, buttons: u32| Pad { buttons, ..left(x, y) };
    let mut e = single("joystick", "radial_menu", &items, r#""touch_menu_position_x" "20""#);
    let shown = e.step(ms(0), &left(0.0, 0.9));
    let menu = &shown.menus[0];
    assert_eq!((menu.radial, menu.selected, menu.items[1].as_str(), menu.place), (true, Some(1), "Item 1", [20.0, 50.0]));
    assert_eq!(held(&shown), "", "it waits for the click");
    assert_eq!([click(0.9, 0.0, 0x40), click(0.0, -0.9, 0x40), click(-0.9, 0.0, 0x40)].map(|p| held(&e.step(ms(4), &p))), ["2", "3", "4"]);
    assert!(e.step(ms(8), &Pad::default()).menus.is_empty());
    let mut e = single("joystick", "radial_menu", &items, r#""touchmenu_button_fire_type" "2""#);
    assert_eq!([left(0.9, 0.0), Pad::default(), Pad::default()].iter().enumerate().map(|(n, p)| held(&e.step(ms(n as u64 * 60), p))).collect::<Vec<_>>(), ["", "2", ""], "on letting go");
}

#[test]
fn a_menu_on_a_mode_shift_sends_its_item_when_the_shift_ends() {
    let mut e = engine(&format!(r#""group" {{ "id" "0" "mode" "joystick_move" }}
        "group" {{ "id" "1" "mode" "switches" "inputs" {{ {} }} }}
        "group" {{ "id" "2" "mode" "radial_menu" "inputs" {{ {} {} }} "settings" {{ "touchmenu_button_fire_type" "2" }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" "1" "switch active" }} }}"#,
        input("left_bumper", "mode_shift right_joystick 2"), input("touch_menu_button_1", "key_press 1"), input("touch_menu_button_2", "key_press 2")));
    let right = |y: f32, buttons| Pad { right: [0.0, y], buttons, ..Pad::default() };
    let seen: Vec<_> = [right(0.0, LB), right(0.0, LB), right(-1.0, LB), right(-1.0, 0), right(-1.0, 0)].iter().enumerate().map(|(n, p)| held(&e.step(ms(n as u64 * 60), p))).collect();
    assert_eq!(seen, ["", "", "", "2", ""]);
    assert_eq!(e.step(ms(400), &right(-1.0, 0)).pad.right, [0.0, -1.0], "the stick is a stick again");
}

#[test]
fn a_touch_menu_is_a_grid() {
    let items: String = (0..9).map(|n| input(&format!("touch_menu_button_{n}"), &format!("key_press {n}"))).collect();
    let mut e = single("left_trackpad", "touch_menu", &items, r#""touchmenu_button_fire_type" "3""#);
    let touch = |x: f32, y: f32| Pad { pads: [Some([x, y]), None, None], ..Pad::default() };
    assert_eq!([touch(-0.9, 0.9), touch(0.0, 0.0), touch(0.9, -0.9)].map(|p| held(&e.step(ms(4), &p))), ["0", "4", "8"]);
    // More places than commands: what is drawn has as many as what is chosen from.
    let items: String = (0..5).map(|n| input(&format!("touch_menu_button_{n}"), &format!("key_press {n}, Item {n}"))).collect();
    let mut e = single("left_trackpad", "touch_menu", &items, r#""touchmenu_button_fire_type" "3" "touch_menu_button_count" "9""#);
    let menu = e.step(ms(4), &touch(0.9, 0.9)).menus.remove(0);
    assert_eq!((menu.selected, menu.items.len(), menu.items[2].as_str(), menu.items[8].as_str()), (Some(2), 9, "Item 2", ""));
}

#[test]
fn camera_commands_turn_by_degrees() {
    let turn = r#""Full_Press" { "bindings" { "binding" "controller_action dots_per_360_calibration_spin 360 100" } }"#;
    let mut e = with_a(turn);
    let sum: f32 = (0..60).map(|n| e.step(ms(n * 4), &pad(A)).mouse[0]).sum();
    assert!((sum - 4000.0).abs() < 1.0, "{sum}");
    let mut e = with_a(r#""Full_Press" { "bindings" { "binding" "controller_action camera_reset 180 60 90" } }"#);
    let ys: Vec<f32> = [0, 30, 60, 90].map(|t| e.step(ms(t), &pad(A)).mouse[1]).into();
    assert_eq!(ys, [2000.0, 0.0, -1000.0, 0.0]);
}

const NATIVE: &str = r##""actions" { "InGame" { "title" "#Set" } "Menu" { "title" "#Menu" } } "action_layers" { "Aim" { "title" "#Aim" } }
    "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "game_action InGame jump, Jump, " } } "Long_Press" { "bindings" { "binding" "game_action InGame glide" } } } } } }
    "group" { "id" "1" "mode" "joystick_move" "gameactions" { "InGame" "Move" } }
    "group" { "id" "2" "mode" "trigger" "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "game_action InGame fire" } } } } } "gameactions" { "InGame" "Throttle" } }
    "group" { "id" "3" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "game_action Menu select" } } } } } }
    "group" { "id" "4" "mode" "joystick_mouse" "gameactions" { "InGame" "Camera" } }
    "preset" { "id" "0" "name" "InGame" "group_source_bindings" { "0" "button_diamond active" "1" "joystick active" "2" "right_trigger active" "4" "right_joystick active" } }
    "preset" { "id" "1" "name" "Menu" "group_source_bindings" { "3" "button_diamond active" } }
    "preset" { "id" "2" "name" "Aim" "group_source_bindings" { "3" "button_diamond active" } }"##;

#[test]
fn the_games_own_actions_follow_their_activators_too() {
    let mut e = engine(NATIVE);
    let run = |e: &mut Engine, at: u64, p: Pad| { e.step(ms(at), &p); (e.digital("jump").0, e.digital("glide").0) };
    assert_eq!(run(&mut e, 0, pad(A)), (false, false), "it may still become a long press");
    assert_eq!(run(&mut e, 450, pad(A)), (false, true));
    assert_eq!(run(&mut e, 460, pad(0)), (false, false));
    assert_eq!(run(&mut e, 500, pad(A)), (false, false));
    assert_eq!(run(&mut e, 540, pad(0)), (true, false));
    assert_eq!(e.digital("select"), (false, false), "not in this set");
    e.step(ms(600), &Pad { triggers: [0.0, 1.0], left: [1.0, 0.0], right: [1.0, 0.0], ..Pad::default() });
    assert_eq!(e.digital("fire"), (true, true));
    assert_eq!(e.analog("Move"), Some(Motion { mode: 6, x: 1.0, y: 0.0 }));
    assert_eq!(e.analog("Throttle").map(|m| (m.mode, m.x)), Some((10, 1.0)));
    e.step(ms(604), &Pad { right: [1.0, 0.0], ..Pad::default() });
    let camera = e.analog("Camera").unwrap();
    assert!(camera.mode == 7 && camera.x > 5.0, "{camera:?}");
    assert_eq!(e.analog("Camera").unwrap().x, 0.0, "motion is given once");
}

#[test]
fn what_a_file_leaves_out_is_shown_as_it_works() {
    for (source, mode) in [("joystick", "joystick_move"), ("right_joystick", "joystick_move"), ("gyro", "gyro_to_joystick"), ("gyro", "gyro_to_joystick_deflection")] {
        let mut e = single(source, mode, "", "");
        let over = Pad { left: [1.0, 0.0], right: [1.0, 0.0], gyro: Some([0.0, -360.0, 0.0]), ..Pad::default() };
        (0..20).for_each(|n| drop(e.step(ms(n * 4), &over)));
        let pushed = e.step(ms(80), &over).pad;
        let shown = complete(Source::parse(source).unwrap(), &Mode::parse(mode), &Settings::default()).or("output_joystick", 9.0);
        assert_eq!((pushed.left[0] != 0.0, pushed.right[0] != 0.0), (shown == 0.0, shown == 1.0), "{source} {mode}");
    }
    let of = |mode, list: &[(&str, &str)]| {
        let settings = Settings(list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        complete(Source::RightStick, &mode, &settings).or("deadzone_enable_type", 9.0)
    };
    assert_eq!(of(Mode::JoystickMove, &[]), 1.0);
    assert_eq!(of(Mode::JoystickMouse, &[]), 1.0);
    assert_eq!(of(Mode::JoystickMove, &[("deadzone_inner_radius", "5000")]), 2.0, "an older file names only the radius");
    assert_eq!(of(Mode::JoystickMouse, &[("deadzone_enable_type", "0")]), 0.0);
}

#[test]
fn a_stick_as_a_camera_pushes_the_stick_or_moves_the_view_of_the_game() {
    let over = Pad { left: [1.0, 0.0], gyro: Some([0.0, -360.0, 0.0]), ..Pad::default() };
    for (source, pushed) in [("joystick", [1.0, 0.0]), ("gyro", [1.0, 0.0])] {
        let mut e = single(source, "joystick_camera", "", "");
        e.step(ms(0), &over);
        let frame = e.step(ms(4), &over);
        assert_eq!((frame.pad.right, frame.mouse), (pushed, [0.0; 2]), "{source}: one of the two, not both");
        let mut e = engine(&format!(r#""group" {{ "id" "0" "mode" "joystick_camera" "gameactions" {{ "Play" "Look" }} }}
            "preset" {{ "id" "0" "name" "Play" "group_source_bindings" {{ "0" "{source} active" }} }}"#));
        e.step(ms(0), &over);
        e.step(ms(4), &over);
        let look = e.analog("Look").unwrap();
        assert!(look.mode == 8 && look.x > 5.0, "{source}: {look:?}");
    }
}

#[test]
fn the_game_chooses_its_sets_and_the_rest_of_the_controller_passes() {
    let mut e = engine(NATIVE);
    assert_eq!(e.step(ms(0), &pad(A | B)).pad.buttons, (A | B) as u16, "a game with actions of its own still gets its gamepad");
    e.use_set(1);
    e.step(ms(4), &pad(A));
    assert_eq!(e.digital("select"), (false, true), "A was down already");
    e.step(ms(8), &pad(0));
    e.step(ms(12), &pad(A));
    assert_eq!(e.digital("select"), (true, true));
    e.use_set(0);
    e.add_layer(2);
    assert_eq!((e.sets(), e.digital("jump").1, e.digital("select").1), ((0, &[2][..]), false, true));
    e.remove_layer(2);
    assert!(e.digital("jump").1);
    assert_eq!(Engine::origins(e.layout(), 0, "jump", false), [(Source::Diamond, "button_a".to_string())]);
    assert_eq!(Engine::origins(e.layout(), 0, "Move", true), [(Source::LeftStick, String::new())]);
}

#[test]
fn single_bindings_of_an_older_aurora_leave_the_rest_of_the_pad() {
    let mut e = engine(r#""aurora_bindings" { "A" "pad B" "B" "pad A" "LT" "pad RT" "X" "unassigned" "LS ↑" "key_press W" }"#);
    e.rest = Rest { left: 0.0, right: 0.0, trigger: 0.0 };
    let frame = e.step(ms(0), &Pad { buttons: A | 0x8000 | X | button::GUIDE, triggers: [0.8, 0.0], left: [0.5, 0.9], ..Pad::default() });
    assert_eq!(frame.pad.buttons, 0xa400, "A is B, Y and the guide button stay, X does nothing");
    assert_eq!(frame.pad.triggers, [0.0, 1.0]);
    assert_eq!((frame.pad.left, held(&frame).as_str()), ([0.5, 0.0], "W"), "only the way up belongs to the key");
    let mut e = with_a(&act("Full_Press", "E", ""));
    assert_eq!(e.step(ms(0), &pad(A | B)).pad.buttons, 0, "a layout of Steam says everything the game gets");
}

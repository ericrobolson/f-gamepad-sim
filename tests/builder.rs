use f_gamepad_sim::{Button, Control, Key, KeyCode, Mouse, Script};
#[test]
fn typed_chords_and_releases() {
    let script = Script::new()
        .wait(2)
        .hold(Key::W, 30)
        .press(Button::A)
        .press(Button::A)
        .move_mouse(12, -3)
        .click(Mouse::Left)
        .hold([Button::X, Button::Y], 10)
        .hold(
            [
                Control::LeftStick(0.25, -1.),
                Control::RightTrigger(0.5),
                KeyCode::KEY_F12.into(),
                Mouse::Right.into(),
                Button::Down.into(),
            ],
            2,
        );
    assert_eq!(
        script.as_ref(),
        "2\n30,KEY_W\n1,A\n1\n1,A\n1\n1,MOVE(12,-3)\n1,BTN_LEFT\n1\n10,X,Y\n2,LS(0.25,-1),RT(0.5),KEY_F12,BTN_RIGHT,D\n"
    );
    assert_eq!(script.check().unwrap().len(), 11);
    for bad in [
        Script::new().wait(0),
        Script::new().press([Button::Up, Button::Down]),
        Script::new().press(Control::RightTrigger(1.1)),
    ] {
        assert!(bad.check().is_err())
    }
}

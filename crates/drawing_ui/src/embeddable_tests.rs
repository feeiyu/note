use super::*;
use crate::{Popup, Tool, embeddable};

#[test]
fn iframe_input_retains_only_a_validated_url() {
    assert_eq!(
        embeddable::normalize(r#"<iframe allow="camera" src="https://www.youtube.com/embed/id?start=30&amp;end=45" onload="evil()"></iframe>"#).as_deref(),
        Some("https://www.youtube.com/embed/id?start=30&end=45")
    );
    for text in [
        "<iframe src='javascript:evil()'></iframe>",
        "<iframe srcdoc='hi'></iframe>",
        "<script src='https://youtube.com'></script>",
        "file:///example",
        "https://user:password@example.org",
        "ordinary",
        "",
    ] {
        assert!(embeddable::from_clipboard(text).is_none(), "{text}");
    }
}

#[gpui::test]
fn imported_iframe_is_inert_even_when_open_is_requested(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let source = br#"{"type":"excalidraw","elements":[
      {"type":"iframe","id":"embed","x":320,"y":200,"width":300,"height":150,
       "link":"javascript:alert(1)","customData":{"html":"<script>ignored()</script>"}}
    ]}"#;
    editor.update(visual, |e, cx| {
        e.document =
            drawing::Document::new(drawing::excalidraw::decode(source, Limits::default()).unwrap());
        e.set_selection(["embed".to_owned()].into());
        assert_eq!(
            e.single_embed().unwrap().attributes.link.as_deref(),
            Some("javascript:alert(1)")
        );
        e.open_link(cx);
        cx.notify();
    });
    visual.run_until_parked();
    assert_eq!(visual.opened_url(), None);
}

#[gpui::test]
fn all_sites_paste_as_url_cards_and_double_click_only_edits(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let position = drawing_origin(visual) + point(px(440.), px(400.));
    visual.simulate_mouse_move(position, None, Default::default());
    for url in [
        "https://example.org/path?q=test#part",
        "https://youtube.com/shorts/clip",
    ] {
        visual.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.into())));
        visual.simulate_keystrokes("ctrl-v ctrl-c ctrl-v");
        editor.read_with(visual, |e, _| {
            assert!(e.popup.is_none());
            assert_eq!(
                e.single_embed().unwrap().attributes.link.as_deref(),
                Some(url)
            );
        });
        visual.simulate_keystrokes("escape");
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            click_count: 2,
            position,
            ..Default::default()
        });
        visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
        assert!(visual.debug_bounds("drawing-link-input").is_some());
        visual.simulate_keystrokes("escape");
        assert_eq!(visual.opened_url(), None);
    }
    assert_eq!(editor.read_with(visual, |e, _| e.scene().elements.len()), 4);
    button(visual, "drawing-open-link");
    assert_eq!(
        visual.opened_url().as_deref(),
        Some("https://youtube.com/shorts/clip")
    );
}

#[gpui::test]
fn embed_tool_creates_an_inert_card_and_edits_the_link(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    button(visual, "drawing-more-tools");
    button(visual, "drawing-tool-embeddable");
    let origin = drawing_origin(visual) + point(px(220.), px(200.));
    drag(visual, origin, origin + point(px(400.), px(225.)));
    assert!(visual.debug_bounds("drawing-link-input").is_some());
    visual.simulate_input("mailto:no@example.com");
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert!(matches!(e.popup, Some(Popup::Link(_))));
        assert_eq!(e.tool, Tool::Select);
        let element = e.single_embed().unwrap();
        assert_eq!(element.geometry.width, 400.);
        assert_eq!(element.geometry.height, 225.);
        assert_eq!(element.style.roundness.unwrap().kind, 3);
        assert!(element.attributes.link.is_none());
    });
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("https://youtu.be/abc?t=1m5s");
    visual.simulate_keystrokes("enter enter");
    editor.read_with(visual, |e, _| {
        assert!(matches!(e.popup, Some(Popup::Link(_))));
        assert_eq!(
            e.single_embed().unwrap().attributes.link.as_deref(),
            Some("https://youtu.be/abc?t=1m5s")
        );
    });
    assert_eq!(visual.opened_url(), None);
    visual.simulate_keystrokes("escape ctrl-k");
    button(visual, "drawing-remove-link");
    editor.read_with(visual, |e, _| {
        assert!(e.single_embed().unwrap().attributes.link.is_none())
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert!(e.single_embed().unwrap().attributes.link.is_some())
    });
}

//! Integration tests for the console, chat, preferences and server browser
//! models. Everything goes through the public API, the way the client uses it.

use osp_core::bitmap::Bitmap;
use osp_ui::chat::{ChatKind, ChatLog, format_timestamp};
use osp_ui::console::{Console, ConsoleKey, LineEditor};
use osp_ui::preferences::{PreferenceCategory, PreferenceItem, Preferences};
use osp_ui::server_list::{ServerEntry, ServerList};
use osp_ui::view::Rect;

fn count_nonzero(bitmap: &Bitmap, rect: Rect) -> usize {
    let mut count = 0;
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            if x < 0 || y < 0 || x as usize >= bitmap.width() || y as usize >= bitmap.height() {
                continue;
            }
            if bitmap.get_pixel(x, y).unwrap() != 0 {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn line_editor_inserts_deletes_and_navigates() {
    let mut editor = LineEditor::new();
    assert!(editor.is_empty());
    for ch in "hello".chars() {
        assert!(editor.insert_char(ch));
    }
    assert_eq!(editor.text(), "hello");
    assert_eq!(editor.cursor(), 5);
    assert_eq!(editor.char_count(), 5);

    assert!(editor.move_left());
    assert!(editor.move_left());
    assert_eq!(editor.cursor(), 3);
    assert!(editor.insert_char('X'));
    assert_eq!(editor.text(), "helXlo");
    assert!(editor.backspace());
    assert_eq!(editor.text(), "hello");
    assert_eq!(editor.cursor(), 3);
    assert!(editor.delete());
    assert_eq!(editor.text(), "helo");

    assert!(editor.insert_char('é'));
    assert_eq!(editor.text(), "heléo");
    assert_eq!(editor.char_count(), 5);
    assert!(!editor.insert_char('\n'));
    assert!(!editor.insert_char('\t'));

    assert!(editor.move_home());
    assert_eq!(editor.cursor(), 0);
    assert!(!editor.move_left());
    assert!(editor.move_end());
    assert_eq!(editor.cursor(), 5);
    assert!(editor.set_cursor(2));
    assert!(!editor.set_cursor(2));
    assert!(editor.set_cursor(999));
    assert_eq!(editor.cursor(), 5);
    assert!(!editor.set_cursor(999));

    editor.set_text("abc");
    assert_eq!(editor.text(), "abc");
    assert_eq!(editor.cursor(), 3);
    editor.clear();
    assert!(editor.is_empty());
    assert_eq!(editor.cursor(), 0);
}

#[test]
fn console_completion_filters_and_extends_prefix() {
    let mut console = Console::new().with_commands(["quit", "quick", "status"]);
    console.editor_mut().set_text("qu");
    assert_eq!(console.completion_candidates(), vec!["quit", "quick"]);
    assert!(console.complete());
    assert_eq!(console.input_text(), "qui");
    assert_eq!(console.cursor(), 3);
    assert!(!console.complete());

    console.clear_input();
    console.editor_mut().set_text("ST");
    assert_eq!(console.completion_candidates(), vec!["status"]);
    assert!(console.complete());
    assert_eq!(console.input_text(), "status");

    console.editor_mut().set_text("quit arg");
    assert_eq!(console.completion_candidates(), vec!["quit"]);
    assert!(!console.complete());

    console.editor_mut().set_text("zz");
    assert!(console.completion_candidates().is_empty());
    assert!(!console.complete());

    console.add_command("status");
    assert_eq!(console.commands().len(), 3);
}

#[test]
fn console_submits_and_walks_history() {
    let mut console = Console::new();
    console.editor_mut().set_text("  one  ");
    assert_eq!(console.submit(), "one");
    assert_eq!(console.history(), &["one".to_owned()]);
    assert_eq!(console.input_text(), "");
    assert_eq!(console.submit(), "");

    console.editor_mut().set_text("two");
    assert_eq!(
        console.handle_key(ConsoleKey::Enter),
        Some("two".to_owned())
    );
    assert_eq!(console.history().len(), 2);

    assert!(console.history_up());
    assert_eq!(console.input_text(), "two");
    assert!(console.history_up());
    assert_eq!(console.input_text(), "one");
    assert!(!console.history_up());
    assert_eq!(console.input_text(), "one");
    assert!(console.history_down());
    assert_eq!(console.input_text(), "two");
    assert!(console.history_down());
    assert_eq!(console.input_text(), "");
    assert!(!console.history_down());

    console.editor_mut().set_text("draft");
    assert!(console.history_up());
    assert_eq!(console.input_text(), "two");
    assert!(console.history_down());
    assert_eq!(console.input_text(), "draft");

    console.handle_key(ConsoleKey::Escape);
    assert_eq!(console.input_text(), "");
    console.clear_history();
    assert!(console.history().is_empty());
    assert!(!console.history_up());
}

#[test]
fn console_log_caps_scrollback_and_draws_cursor() {
    let mut console = Console::new().with_max_output_lines(3);
    for index in 0..5 {
        console.push_output(format!("line {index}"));
    }
    assert_eq!(console.output().len(), 3);
    assert_eq!(console.output()[0].text, "line 2");
    assert_eq!(console.output()[2].text, "line 4");

    assert_eq!(console.scroll_offset(), 0);
    console.scroll_up(1);
    assert_eq!(console.scroll_offset(), 1);
    console.scroll_up(100);
    assert_eq!(console.scroll_offset(), 2);
    console.scroll_down(1);
    assert_eq!(console.scroll_offset(), 1);
    console.scroll_down(100);
    assert_eq!(console.scroll_offset(), 0);

    console.layout(Rect::new(0, 0, 320, 200));
    let mut visible = Bitmap::new(320, 200).unwrap();
    console.draw(&mut visible);
    assert!(count_nonzero(&visible, Rect::new(0, 0, 320, 200)) > 0);

    // The prompt starts at x=6 and is five pixels wide; the input text starts
    // at x=15. With an empty line the cursor block sits exactly there.
    let cursor_x = 15;
    let cursor_y = 187;
    let cursor_pixel = visible.get_pixel(cursor_x, cursor_y).unwrap();

    console.cursor_visible = false;
    let mut hidden = Bitmap::new(320, 200).unwrap();
    console.draw(&mut hidden);
    assert_ne!(cursor_pixel, hidden.get_pixel(cursor_x, cursor_y).unwrap());

    console.cursor_visible = true;
    console.cursor_blink = true;
    console.cursor_blink_interval = 0.5;
    console.tick(0.6);
    assert!(!console.cursor_visible);
    console.tick(0.5);
    assert!(console.cursor_visible);

    console.set_max_output_lines(1);
    assert_eq!(console.output().len(), 1);
    console.clear_output();
    assert!(console.output().is_empty());
}

#[test]
fn chat_fades_prunes_and_caps_lines() {
    let mut chat = ChatLog::new().with_max_lines(3).with_fade(2.0, 3.0);
    chat.push_global("Alice", "one", 0.0);
    chat.push_team("Bob", "two", 1.0);
    chat.push_system("notice", 2.0);
    assert_eq!(chat.len(), 3);

    chat.push_global("Carol", "four", 3.0);
    assert_eq!(chat.len(), 3);
    assert_eq!(chat.messages()[0].kind, ChatKind::Team);
    assert_eq!(chat.messages()[0].text, "two");
    assert_eq!(chat.messages()[2].text, "four");

    let team = &chat.messages()[0];
    assert!((team.age(3.5) - 2.5).abs() < 1e-6);
    let alpha = chat.message_alpha(team, 3.5);
    assert!(alpha > 0.8 && alpha < 0.9, "alpha was {alpha}");
    assert_eq!(chat.alpha(0, 1.0), Some(1.0));
    assert_eq!(chat.is_expired(0, 6.0), Some(true));

    chat.prune(10.0);
    assert!(chat.is_empty());

    chat.push_system("first", 0.0);
    chat.push_system("second", 0.0);
    chat.set_max_lines(1);
    assert_eq!(chat.len(), 1);
    assert_eq!(chat.messages()[0].text, "second");

    assert_eq!(format_timestamp(0.0), "[00:00]");
    assert_eq!(format_timestamp(65.9), "[01:05]");
    assert_eq!(format_timestamp(-3.0), "[00:00]");
}

#[test]
fn chat_input_line_and_drawing() {
    let mut chat = ChatLog::new();
    chat.layout(Rect::new(10, 10, 300, 100));
    let mut empty = Bitmap::new(320, 120).unwrap();
    chat.draw(&mut empty, 0.0);
    let region = Rect::new(10, 10, 300, 100);
    let empty_pixels = count_nonzero(&empty, region);
    assert_eq!(empty_pixels, (region.width * region.height) as usize);

    chat.push_global("Alice", "hello world", 0.0);
    let mut with_message = Bitmap::new(320, 120).unwrap();
    chat.draw(&mut with_message, 0.0);
    assert_ne!(
        with_message.pixels(),
        empty.pixels(),
        "a message should change the panel pixels"
    );

    chat.open_input(ChatKind::Team);
    assert!(chat.is_input_open());
    assert_eq!(chat.input_kind(), Some(ChatKind::Team));
    chat.handle_input_key(ConsoleKey::Char('h'));
    chat.handle_input_key(ConsoleKey::Char('i'));
    assert_eq!(chat.input_text(), Some("hi"));

    let mut with_input = Bitmap::new(320, 120).unwrap();
    chat.draw(&mut with_input, 0.0);
    assert_ne!(
        with_input.pixels(),
        with_message.pixels(),
        "the input line should change the panel pixels"
    );

    assert_eq!(
        chat.handle_input_key(ConsoleKey::Enter),
        Some((ChatKind::Team, "hi".to_owned()))
    );
    assert!(!chat.is_input_open());

    chat.open_input(ChatKind::System);
    assert_eq!(chat.input_kind(), Some(ChatKind::Global));
    assert_eq!(chat.submit_input(), None);
    assert!(!chat.is_input_open());

    chat.open_input(ChatKind::Global);
    chat.handle_input_key(ConsoleKey::Escape);
    assert!(!chat.is_input_open());
}

#[test]
fn preferences_navigate_and_change_typed_items() {
    let categories = vec![
        PreferenceCategory::new("Game")
            .with_item(PreferenceItem::boolean("a", "Show FPS", false))
            .with_item(PreferenceItem::integer(
                "b",
                "Field of View",
                90,
                45,
                120,
                5,
            ))
            .with_item(PreferenceItem::number(
                "c",
                "Sensitivity",
                1.0,
                0.1,
                5.0,
                0.1,
            ))
            .with_item(PreferenceItem::text("d", "Name", "Player")),
        PreferenceCategory::new("Misc").with_item(PreferenceItem::choice(
            "e",
            "Language",
            ["English", "Spanish"],
            0,
        )),
    ];
    let mut prefs = Preferences::new(categories);
    assert_eq!(prefs.category_count(), 2);
    assert_eq!(prefs.selected_tab_index(), 0);
    assert_eq!(prefs.item_count(), 4);
    assert_eq!(prefs.selected_item_index(), 0);

    assert!(prefs.increment());
    assert_eq!(prefs.selected_item().unwrap().kind.value_bool(), Some(true));
    assert!(prefs.decrement());
    assert_eq!(
        prefs.selected_item().unwrap().kind.value_bool(),
        Some(false)
    );
    assert!(prefs.activate());
    assert_eq!(prefs.selected_item().unwrap().kind.value_bool(), Some(true));

    assert!(prefs.next_item());
    assert_eq!(prefs.selected_item_index(), 1);
    assert!(prefs.increment());
    assert_eq!(prefs.selected_item().unwrap().kind.value_int(), Some(95));
    assert!(prefs.decrement());
    assert_eq!(prefs.selected_item().unwrap().kind.value_int(), Some(90));
    for _ in 0..20 {
        prefs.decrement();
    }
    assert_eq!(prefs.selected_item().unwrap().kind.value_int(), Some(45));
    assert!(!prefs.activate());

    assert!(prefs.next_item());
    assert!(prefs.increment());
    let float = prefs.selected_item().unwrap().kind.value_float().unwrap();
    assert!((float - 1.1).abs() < 1e-5);

    assert!(prefs.next_item());
    assert!(!prefs.increment());
    assert!(prefs.set_selected_string("New Player"));
    assert_eq!(
        prefs.selected_item().unwrap().kind.value_string(),
        Some("New Player")
    );

    assert!(prefs.next_item());
    assert_eq!(prefs.selected_item_index(), 0);
    assert!(prefs.previous_item());
    assert_eq!(prefs.selected_item_index(), 3);

    assert!(prefs.select_tab(1));
    assert_eq!(prefs.selected_tab_index(), 1);
    assert_eq!(prefs.item_count(), 1);
    assert_eq!(prefs.selected_item_index(), 0);
    let (options, selected) = prefs.selected_item().unwrap().kind.value_enum().unwrap();
    assert_eq!(options[selected], "English");
    assert!(prefs.increment());
    let (_, selected) = prefs.selected_item().unwrap().kind.value_enum().unwrap();
    assert_eq!(selected, 1);
    assert!(prefs.activate());
    let (_, selected) = prefs.selected_item().unwrap().kind.value_enum().unwrap();
    assert_eq!(selected, 0);

    assert!(!prefs.select_tab(99));
    assert!(prefs.previous_tab());
    assert_eq!(prefs.selected_tab_index(), 0);

    let mut empty = Preferences::new(Vec::new());
    assert!(!empty.next_tab());
    assert!(!empty.previous_tab());
    assert!(!empty.next_item());
    assert!(!empty.increment());
    assert!(!empty.activate());
    assert!(empty.selected_item().is_none());
}

#[test]
fn preferences_draw_tabs_items_and_selection() {
    let mut prefs = Preferences::demo();
    prefs.layout(Rect::new(0, 0, 480, 320));
    let mut bitmap = Bitmap::new(480, 320).unwrap();
    prefs.draw(&mut bitmap);
    assert!(count_nonzero(&bitmap, Rect::new(0, 0, 480, 320)) > 0);

    let first_item = prefs.item_rect(0).unwrap();
    let sample = (first_item.x + 2, first_item.y + 2);
    let selected_pixel = bitmap.get_pixel(sample.0, sample.1).unwrap();

    prefs.next_item();
    let mut moved = Bitmap::new(480, 320).unwrap();
    prefs.draw(&mut moved);
    assert_ne!(
        selected_pixel,
        moved.get_pixel(sample.0, sample.1).unwrap(),
        "moving the selection should repaint the item rows"
    );

    let second_tab = prefs.tab_rect(1).unwrap();
    let tab_sample = (second_tab.x + 2, second_tab.y + 2);
    let before_tab = moved.get_pixel(tab_sample.0, tab_sample.1).unwrap();
    assert!(prefs.on_click(second_tab.center().0, second_tab.center().1));
    assert_eq!(prefs.selected_tab_index(), 1);
    let mut tab_changed = Bitmap::new(480, 320).unwrap();
    prefs.draw(&mut tab_changed);
    assert_ne!(
        before_tab,
        tab_changed.get_pixel(tab_sample.0, tab_sample.1).unwrap()
    );

    let misc_tab = prefs.tab_rect(2).unwrap();
    assert!(prefs.on_click(misc_tab.center().0, misc_tab.center().1));
    assert_eq!(prefs.selected_tab_index(), 2);
    let item = prefs.item_rect(1).unwrap();
    assert!(prefs.on_click(item.center().0, item.center().1));
    assert_eq!(prefs.selected_item_index(), 1);
    assert_eq!(prefs.selected_item().unwrap().kind.value_bool(), Some(true));
    assert!(prefs.on_click(item.center().0, item.center().1));
    assert_eq!(
        prefs.selected_item().unwrap().kind.value_bool(),
        Some(false)
    );
    assert!(!prefs.on_click(479, 319));
}

#[test]
fn server_list_selects_sorts_filters_and_removes() {
    let mut list = ServerList::new();
    list.add(ServerEntry::new("a:1234", "Alpha", 4, 10, 50));
    list.add(ServerEntry::new("b:1234", "Beta", 8, 16, 30));
    list.add(ServerEntry::new("c:1234", "Gamma", 0, 8, 80));
    assert_eq!(list.len(), 3);
    assert!(!list.is_empty());
    assert_eq!(list.selected_index(), 0);

    assert!(list.select_next());
    assert_eq!(list.selected_index(), 1);
    assert_eq!(list.selected().unwrap().name, "Beta");
    assert!(list.toggle_favorite());
    assert!(list.entries()[1].favorite);
    assert!(!list.toggle_favorite());
    assert!(!list.entries()[1].favorite);
    assert!(list.toggle_favorite());

    assert_eq!(list.filter("alp").len(), 1);
    assert_eq!(list.filter("B:12").len(), 1);
    assert_eq!(list.filter("").len(), 3);
    assert_eq!(list.find_by_address("c:1234"), Some(2));

    list.sort_by_players();
    assert_eq!(list.entries()[0].name, "Beta");
    assert_eq!(list.entries()[1].name, "Alpha");
    assert_eq!(list.entries()[2].name, "Gamma");
    assert_eq!(list.selected().unwrap().name, "Beta");

    list.sort_by_ping();
    assert_eq!(list.entries()[0].name, "Beta");
    assert_eq!(list.entries()[1].name, "Alpha");

    list.sort_by_name();
    assert_eq!(list.entries()[0].name, "Alpha");
    assert_eq!(list.entries()[2].name, "Gamma");

    list.select(2);
    let removed = list.remove(2).unwrap();
    assert_eq!(removed.name, "Gamma");
    assert_eq!(list.len(), 2);
    assert_eq!(list.selected_index(), 1);

    assert!(list.select_previous());
    assert_eq!(list.selected_index(), 0);
    assert!(!list.select(99));
    assert!(list.remove(99).is_none());

    list.clear();
    assert!(list.is_empty());
    assert_eq!(list.selected_index(), 0);
    assert!(list.selected().is_none());
    assert!(!list.select_next());
    assert!(!list.toggle_favorite());

    assert_eq!(ServerEntry::new("x:1", "X", 2, 8, 10).player_text(), "2/8");
}

#[test]
fn preferences_roundtrip_config_string() {
    let source = Preferences::new(vec![
        PreferenceCategory::new("Game")
            .with_item(PreferenceItem::boolean("show_fps", "Show FPS", true))
            .with_item(PreferenceItem::integer("fov", "FOV", 105, 45, 120, 5))
            .with_item(PreferenceItem::number("sens", "Sens", 2.5, 0.1, 5.0, 0.1))
            .with_item(PreferenceItem::text("name", "Name", "Spade"))
            .with_item(PreferenceItem::choice("mode", "Mode", ["CTF", "TC"], 1)),
    ]);

    let config = source.to_config_string();
    assert!(config.contains("show_fps: 1"));
    assert!(config.contains("fov: 105"));
    assert!(config.contains("mode: TC"));

    let mut target = Preferences::new(vec![
        PreferenceCategory::new("Game")
            .with_item(PreferenceItem::boolean("show_fps", "Show FPS", false))
            .with_item(PreferenceItem::integer("fov", "FOV", 90, 45, 120, 5))
            .with_item(PreferenceItem::number("sens", "Sens", 1.0, 0.1, 5.0, 0.1))
            .with_item(PreferenceItem::text("name", "Name", "Player"))
            .with_item(PreferenceItem::choice("mode", "Mode", ["CTF", "TC"], 0)),
    ]);

    let updated = target.load_config_string(&config);
    assert_eq!(updated, 5);
    assert_eq!(target.to_config_string(), config);

    // Out-of-range values clamp; unknown keys and comments are ignored.
    let updated = target.load_config_string(
        "# comment\n\
         unknown_key: 123\n\
         fov: 999\n\
         show_fps: not-a-bool\n\
         mode: ctf\n",
    );
    assert_eq!(updated, 2);
    assert_eq!(target.items()[0].kind.value_bool(), Some(true));
    assert_eq!(target.items()[1].kind.value_int(), Some(120));
    assert_eq!(target.items()[4].kind.value_enum().map(|(_, i)| i), Some(0));
}

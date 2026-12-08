//! Integration tests for the pure-Rust UI crate.
//!
//! These exercise the public API only, the same way the renderer and the client
//! application will use it.

use osp_core::bitmap::Bitmap;
use osp_ui::font::{BitmapFont, glyph_rows};
use osp_ui::hud::{Hud, Team};
use osp_ui::menu::{Menu, MenuAction, MenuKey};
use osp_ui::view::{Button, Color, Container, Label, Panel, Rect, View};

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
fn font_measures_and_draws_pixels() {
    let font = BitmapFont::new();
    assert_eq!(font.measure_text(""), (0, 0));
    assert_eq!(font.measure_text("A"), (5, 7));
    assert_eq!(font.measure_text("AB"), (11, 7));
    assert_eq!(font.measure_text("A\nB"), (5, 16));

    let mut bitmap = Bitmap::new(32, 16).unwrap();
    assert_eq!(count_nonzero(&bitmap, Rect::new(0, 0, 32, 16)), 0);
    font.draw_text(&mut bitmap, 1, 1, "Hi", Color::WHITE);
    assert!(count_nonzero(&bitmap, Rect::new(0, 0, 32, 16)) > 0);
    assert_eq!(bitmap.get_pixel(0, 0).unwrap(), 0);
}

#[test]
fn font_handles_utf8_with_fallback_glyph() {
    let font = BitmapFont::new();
    assert_eq!(font.measure_text("é"), (5, 7));
    assert_eq!(font.glyph('é'), font.glyph('\u{1f600}'));
    assert_ne!(font.glyph('é'), font.glyph('?'));

    let fallback = glyph_rows('é');
    assert_eq!(fallback[0], 0b11111);
    assert_eq!(fallback[6], 0b11111);

    let mut bitmap = Bitmap::new(16, 10).unwrap();
    font.draw_text(&mut bitmap, 0, 0, "é", Color::WHITE);
    assert!(count_nonzero(&bitmap, Rect::new(0, 0, 16, 10)) > 0);
}

#[test]
fn scaled_font_draws_larger_glyphs() {
    let small = BitmapFont::new();
    let large = BitmapFont::with_scale(2);
    assert_eq!(
        large.measure_text("AB"),
        (small.measure_text("AB").0 * 2, 14)
    );

    let mut bitmap = Bitmap::new(32, 20).unwrap();
    large.draw_text(&mut bitmap, 0, 0, "A", Color::WHITE);
    let dy = count_nonzero(&bitmap, Rect::new(0, 0, 10, 14));
    let dx = count_nonzero(&bitmap, Rect::new(0, 0, 32, 20));
    assert!(dy > 0);
    assert!(dx >= dy);
}

#[test]
fn label_and_panel_draw_into_bitmap() {
    let mut bitmap = Bitmap::new(120, 40).unwrap();

    let mut panel = Panel::new(Color::rgb(20, 30, 40)).with_border(Color::WHITE, 1);
    panel.layout(Rect::new(0, 0, 120, 40));
    panel.draw(&mut bitmap);
    assert_eq!(bitmap.get_pixel(0, 0).unwrap(), Color::WHITE.to_u32());
    assert_eq!(
        bitmap.get_pixel(5, 5).unwrap(),
        Color::rgb(20, 30, 40).to_u32()
    );

    let mut label = Label::new("Hello")
        .with_color(Color::WHITE)
        .with_align(osp_ui::view::Align::Center);
    label.layout(Rect::new(0, 0, 120, 40));
    let before = bitmap.pixels().to_vec();
    label.draw(&mut bitmap);
    assert_ne!(bitmap.pixels(), before.as_slice());
}

#[test]
fn buttons_and_vertical_container_handle_clicks() {
    let mut button = Button::new("Start");
    button.layout(Rect::new(20, 30, 120, 24));
    assert!(!button.on_click(0, 0));
    assert!(button.on_click(80, 42));
    button.set_enabled(false);
    assert!(!button.on_click(80, 42));

    let mut list = Container::new(4).with_padding(0);
    list.add(Label::new("Title"));
    list.add(Button::new("First"));
    list.add(Button::new("Second"));
    list.layout(Rect::new(10, 10, 200, 120));

    assert_eq!(list.len(), 3);
    assert!(list.preferred_height() > 0);

    // Title row is 9 px tall at y=10, then 4 px spacing, so the first button
    // occupies y=23..42 and the second y=46..65.
    assert!(list.on_click(20, 30));
    assert!(list.on_click(20, 50));
    assert!(!list.on_click(20, 100));

    let mut bitmap = Bitmap::new(220, 140).unwrap();
    list.draw(&mut bitmap);
    assert!(count_nonzero(&bitmap, Rect::new(0, 0, 220, 140)) > 0);
}

#[test]
fn hud_draws_expected_regions() {
    let mut bitmap = Bitmap::new(320, 200).unwrap();
    let hud = Hud::new();
    hud.draw(&mut bitmap);

    // Crosshair centre and arms.
    assert_ne!(bitmap.get_pixel(160, 100).unwrap(), 0);
    assert!(count_nonzero(&bitmap, Rect::new(145, 85, 30, 30)) > 0);

    // Health bottom-left, ammo bottom-right, blocks/grenades bottom-centre.
    assert!(count_nonzero(&bitmap, Rect::new(0, 165, 140, 35)) > 0);
    assert!(count_nonzero(&bitmap, Rect::new(180, 165, 140, 35)) > 0);
    assert!(count_nonzero(&bitmap, Rect::new(90, 180, 140, 20)) > 0);

    // Chat is empty by default and appears above the health block.
    let chat_region = Rect::new(0, 140, 140, 30);
    assert_eq!(count_nonzero(&bitmap, chat_region), 0);
    let mut with_chat = Hud::new();
    with_chat.push_chat("hello world");
    let mut chat_bitmap = Bitmap::new(320, 200).unwrap();
    with_chat.draw(&mut chat_bitmap);
    assert!(count_nonzero(&chat_bitmap, chat_region) > 0);
}

#[test]
fn hud_chat_fades_and_expires() {
    let mut hud = Hud::new();
    hud.push_chat("fading");
    assert_eq!(hud.chat.len(), 1);
    assert_eq!(hud.chat[0].alpha(), 1.0);
    hud.tick(4.0);
    assert!(hud.chat[0].alpha() < 1.0 && hud.chat[0].alpha() > 0.0);
    hud.tick(10.0);
    assert!(hud.chat.is_empty());
}

#[test]
fn hud_alive_status_and_scoreboard_change_pixels() {
    let alive = Hud::new();
    let mut alive_bitmap = Bitmap::new(320, 200).unwrap();
    alive.draw(&mut alive_bitmap);

    let mut dead = Hud::new();
    dead.alive = false;
    let mut dead_bitmap = Bitmap::new(320, 200).unwrap();
    dead.draw(&mut dead_bitmap);

    let status_region = Rect::new(130, 8, 60, 12);
    assert!(count_nonzero(&alive_bitmap, status_region) > 0);
    assert!(count_nonzero(&dead_bitmap, status_region) > 0);
    assert_ne!(
        alive_bitmap.get_pixel(160, 10).unwrap(),
        dead_bitmap.get_pixel(160, 10).unwrap()
    );

    dead.add_score(Team::Blue, "Alice", 12);
    dead.add_score(Team::Red, "Bob", 9);
    dead.add_score(Team::Green, "Carol", 15);
    dead.toggle_scoreboard();

    let mut hidden_bitmap = Bitmap::new(320, 200).unwrap();
    let mut shown_bitmap = Bitmap::new(320, 200).unwrap();
    let hidden = Hud {
        scoreboard_visible: false,
        ..dead.clone()
    };
    hidden.draw(&mut hidden_bitmap);
    dead.draw(&mut shown_bitmap);

    let table_region = Rect::new(60, 40, 200, 120);
    assert!(
        count_nonzero(&shown_bitmap, table_region) > count_nonzero(&hidden_bitmap, table_region)
    );
}

#[test]
fn menu_navigates_and_activates() {
    let mut menu = Menu::main();
    assert_eq!(menu.items().len(), 3);
    assert_eq!(menu.items()[0].label, "Join server");
    assert_eq!(menu.items()[1].label, "Preferences");
    assert_eq!(menu.items()[2].label, "Quit");
    assert_eq!(menu.selected(), 0);

    menu.select_next();
    assert_eq!(menu.selected(), 1);
    menu.select_previous();
    assert_eq!(menu.selected(), 0);
    menu.select_previous();
    assert_eq!(menu.selected(), 2);
    assert_eq!(menu.activate(), MenuAction::Quit);

    menu.layout(Rect::new(0, 0, 320, 200));
    let second = menu.item_rect(1).unwrap();
    let (second_x, second_y) = second.center();

    assert!(menu.on_mouse_move(second_x, second_y));
    assert_eq!(menu.selected(), 1);
    assert_eq!(
        menu.on_click(second_x, second_y),
        Some(MenuAction::Preferences)
    );
    assert_eq!(menu.activate(), MenuAction::Preferences);

    assert_eq!(menu.on_key(MenuKey::Down), None);
    assert_eq!(menu.selected(), 2);
    assert_eq!(menu.on_key(MenuKey::Enter), Some(MenuAction::Quit));
    assert_eq!(menu.on_key(MenuKey::Escape), None);

    menu.select_previous();
    menu.select_previous();
    assert_eq!(menu.activate(), MenuAction::JoinServer);
}

#[test]
fn menu_draws_title_items_and_selection() {
    let mut menu = Menu::main();
    menu.layout(Rect::new(0, 0, 320, 200));
    let mut bitmap = Bitmap::new(320, 200).unwrap();
    menu.draw(&mut bitmap);
    assert!(count_nonzero(&bitmap, Rect::new(0, 0, 320, 200)) > 0);

    let first = menu.item_rect(0).unwrap();
    let mut selected_only = Bitmap::new(320, 200).unwrap();
    menu.draw(&mut selected_only);
    assert!(
        count_nonzero(
            &selected_only,
            Rect::new(first.x, first.y, first.width, first.height)
        ) > 0
    );

    menu.select_next();
    let mut other_selection = Bitmap::new(320, 200).unwrap();
    menu.draw(&mut other_selection);
    assert_ne!(
        selected_only
            .get_pixel(first.center().0, first.center().1)
            .unwrap(),
        other_selection
            .get_pixel(first.center().0, first.center().1)
            .unwrap()
    );
}

#[test]
fn color_packing_matches_bitmap_byte_order() {
    let color = Color::rgba(1, 2, 3, 4);
    assert_eq!(color.to_u32(), 0x0403_0201);
    assert_eq!(Color::from_u32(color.to_u32()), color);
    assert_eq!(Color::WHITE.to_u32().to_le_bytes(), [255, 255, 255, 255]);
}

use std::collections::BTreeMap;

use gpui::{Modifiers, TestAppContext, VisualTestContext, size};
use gpui_kit::component::{Root, dialog::Confirm};
use openlogi_core::binding::{Action, KeyCombo, RingAction};
use openlogi_core::config::Config;

use super::*;
use crate::services::assets::AssetResolver;
use crate::services::i18n::LOCALE_LOCK;
use crate::state::tests::{KNOWN_MOUSE_KEY, direct_inventory};
use crate::state::{ConfigPersistence, Sources};

/// A ring whose top slot sends `Super+K`, optionally named by the user.
fn shortcut_layout(label: Option<&str>) -> ActionRingLayout {
    let combo: KeyCombo = "Super+K".parse().expect("a valid chord");
    let action = RingAction::new(Action::CustomShortcut(combo)).expect("a valid ring action");
    let mut layout = ActionRingLayout {
        slots: BTreeMap::new(),
    };
    layout.set_action(ActionRingSlot::Top, Some(action));
    layout.set_label(ActionRingSlot::Top, label.map(str::to_owned));
    layout
}

#[test]
fn preview_names_a_slot_by_its_custom_label() {
    let layout = shortcut_layout(Some("Kitty"));

    assert_eq!(
        entry_caption(&layout.slots[&ActionRingSlot::Top]).as_ref(),
        "Kitty"
    );
}

#[test]
fn preview_names_an_unlabelled_slot_by_its_action() {
    let layout = shortcut_layout(None);

    assert_eq!(
        entry_caption(&layout.slots[&ActionRingSlot::Top]).as_ref(),
        "Super+K"
    );
}

/// The panel in a column narrower than the ring and the slot editor side
/// by side, as the Actions Ring tab is at the main window's minimum width.
struct NarrowHost {
    panel: Entity<ActionRingPanel>,
}

impl Render for NarrowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(NARROW_W)).child(self.panel.clone())
    }
}

const NARROW_W: f32 = 500.;

/// Draw the panel in the narrow column with an ephemeral config.
fn draw_narrow_panel(cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let (commands, _) = tokio::sync::mpsc::unbounded_channel();
        let resolver = AssetResolver::new();
        let state =
            cx.new(|_| AppState::new(Sources::in_memory(Config::ephemeral(), &resolver, commands)));
        AppState::set_global(state, cx);
    });
    let (_, cx) = cx.add_window_view(|_, cx| NarrowHost {
        panel: cx.new(ActionRingPanel::new),
    });
    cx.simulate_resize(size(px(800.), px(1200.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

#[gpui::test]
fn the_slot_editor_wraps_below_the_ring_in_a_narrow_column(cx: &mut TestAppContext) {
    let cx = draw_narrow_panel(cx);

    let editor = cx
        .debug_bounds("ring-slot-editor")
        .expect("the slot editor renders");
    assert!(
        editor.left() >= px(0.) && editor.right() <= px(NARROW_W),
        "the slot editor {editor:?} must stay inside the {NARROW_W}px column"
    );
    assert!(
        editor.top() >= px(PREVIEW_SIZE),
        "the slot editor {editor:?} wraps below the ring"
    );
}

/// The Small / Medium / Large segment sits under the Ring size caption, at
/// the row's leading edge, instead of beside the text where it would leave
/// the caption a few words per line.
#[gpui::test]
fn the_ring_size_segment_sits_under_its_caption(cx: &mut TestAppContext) {
    let cx = draw_narrow_panel(cx);

    let row = cx
        .debug_bounds("ring-size-row")
        .expect("the ring size row renders");
    let segment = cx
        .debug_bounds("ring-size-row-control")
        .expect("the ring size segment renders");
    assert_eq!(
        segment.left(),
        row.left(),
        "the segment {segment:?} starts at the row's leading edge {row:?}"
    );
    assert!(
        segment.top() > row.top() && segment.bottom() <= row.bottom(),
        "the segment {segment:?} is the row's last line {row:?}"
    );
    assert!(
        segment.right() <= row.right(),
        "the segment {segment:?} stays inside the row {row:?}"
    );
}

fn open_rooted_panel(cx: &mut TestAppContext, config: Config) -> &mut VisualTestContext {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let (commands, _) = tokio::sync::mpsc::unbounded_channel();
        let resolver = AssetResolver::new();
        let state = cx.new(|_| {
            AppState::new(Sources {
                inventories: &[direct_inventory([0xa3, 0x93, 0xca, 0xe0])],
                persistence: ConfigPersistence::MemoryOnly,
                ..Sources::in_memory(config, &resolver, commands)
            })
        });
        AppState::set_global(state, cx);
    });
    let (_, visual) = cx.add_window_view(|window, cx| {
        let panel = cx.new(ActionRingPanel::new);
        Root::new(panel, window, cx)
    });
    visual.simulate_resize(size(px(1000.), px(900.)));
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual
}

fn click_control(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("`{selector}` should be rendered"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui::test]
fn custom_setup_named_lowercase_default_does_not_collide_with_default_tab(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");

    let mut config = Config::ephemeral();
    let device = config.devices.entry(KNOWN_MOUSE_KEY.into()).or_default();
    device.action_ring.create_setup("default").unwrap();
    device
        .action_ring
        .setup_mut(Some("default"))
        .unwrap()
        .default
        .set_action(
            ActionRingSlot::Top,
            Some(RingAction::new(Action::Screenshot).unwrap()),
        );

    let cx = open_rooted_panel(cx, config);

    let builtin_tab = cx
        .debug_bounds("action-ring:setup:default")
        .expect("built-in Default tab renders");
    let custom_tab = cx
        .debug_bounds("action-ring:setup:custom:default")
        .expect("custom 'default' tab renders with distinct id");
    assert_ne!(
        builtin_tab, custom_tab,
        "built-in Default and custom 'default' tabs must not collide"
    );
    assert!(cx.debug_bounds("action-ring:setup-options").is_none());

    click_control(cx, "action-ring:setup:custom:default");
    assert!(cx.debug_bounds("action-ring:setup-options").is_some());
    cx.update(|_, cx| {
        let state = AppState::try_read(cx).unwrap();
        assert_eq!(state.editing_action_ring_setup(), Some("default"));
        assert_eq!(
            state.current_action_ring_layout().slots[&ActionRingSlot::Top].action(),
            &Action::Screenshot
        );
    });

    click_control(cx, "action-ring:setup:default");
    assert!(cx.debug_bounds("action-ring:setup-options").is_none());
    cx.update(|_, cx| {
        let state = AppState::try_read(cx).unwrap();
        assert_eq!(state.editing_action_ring_setup(), None);
        assert_eq!(
            state.current_action_ring_layout().slots[&ActionRingSlot::Top].action(),
            &Action::Cut
        );
    });
}

fn submit_setup_name(cx: &mut VisualTestContext, name: &str, replace_existing: bool) {
    if replace_existing {
        cx.simulate_keystrokes("cmd-a");
    }
    if !name.is_empty() {
        cx.simulate_input(name);
    }
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click_control(cx, "dialog-save");
}

#[gpui::test]
fn setup_switcher_dialogs_create_rename_duplicate_delete_and_validate_names(
    cx: &mut TestAppContext,
) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");

    let cx = open_rooted_panel(cx, Config::ephemeral());

    // 1. New Setup dialog validates empty and reserved "Default" names, then creates "Gaming"
    click_control(cx, "action-ring:add-setup");
    assert!(cx.debug_bounds("dialog-save").is_some());
    assert!(cx.debug_bounds("dialog-cancel").is_some());
    assert!(
        cx.debug_bounds("action-ring:setup-name-error:empty")
            .is_none()
    );

    submit_setup_name(cx, "", false);
    assert!(
        cx.debug_bounds("action-ring:setup-name-error:empty")
            .is_some()
    );
    assert!(cx.debug_bounds("dialog-save").is_some());

    submit_setup_name(cx, "Default", false);
    assert!(
        cx.debug_bounds("action-ring:setup-name-error:exists")
            .is_some()
    );
    assert!(cx.debug_bounds("dialog-save").is_some());

    submit_setup_name(cx, "Gaming", true);
    assert!(cx.debug_bounds("dialog-save").is_none());
    assert!(cx.debug_bounds("action-ring:setup:custom:Gaming").is_some());
    assert!(cx.debug_bounds("action-ring:setup-options").is_some());
    cx.update(|_, cx| {
        assert_eq!(
            AppState::try_read(cx).unwrap().editing_action_ring_setup(),
            Some("Gaming")
        );
    });

    // 2. Duplicate name validation error + cancel closes cleanly
    click_control(cx, "action-ring:add-setup");
    submit_setup_name(cx, "Gaming", false);
    assert!(
        cx.debug_bounds("action-ring:setup-name-error:exists")
            .is_some()
    );
    click_control(cx, "dialog-cancel");
    assert!(cx.debug_bounds("dialog-save").is_none());

    // 3. Rename Gaming -> Esports via setup options menu
    click_control(cx, "action-ring:setup-options");
    click_control(cx, "action-ring:setup-options:rename");
    submit_setup_name(cx, "Esports", true);
    assert!(cx.debug_bounds("dialog-save").is_none());
    assert!(cx.debug_bounds("action-ring:setup:custom:Gaming").is_none());
    assert!(
        cx.debug_bounds("action-ring:setup:custom:Esports")
            .is_some()
    );
    cx.update(|_, cx| {
        let state = AppState::try_read(cx).unwrap();
        assert_eq!(state.editing_action_ring_setup(), Some("Esports"));
        assert!(state.current_action_ring().setups.contains_key("Esports"));
    });

    // 4. Duplicate Esports -> "Esports Copy" via setup options menu
    click_control(cx, "action-ring:setup-options");
    click_control(cx, "action-ring:setup-options:duplicate");
    click_control(cx, "dialog-save");
    assert!(
        cx.debug_bounds("action-ring:setup:custom:Esports Copy")
            .is_some()
    );

    // 5. Delete "Esports Copy" via setup options alert dialog
    click_control(cx, "action-ring:setup-options");
    click_control(cx, "action-ring:setup-options:delete");
    assert!(cx.debug_bounds("dialog-0").is_some());
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(Confirm { secondary: false }), cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("dialog-0").is_none());
    assert!(
        cx.debug_bounds("action-ring:setup:custom:Esports Copy")
            .is_none()
    );
    assert!(cx.debug_bounds("action-ring:setup-options").is_none());
    cx.update(|_, cx| {
        let state = AppState::try_read(cx).unwrap();
        assert_eq!(state.editing_action_ring_setup(), None);
        assert!(
            !state
                .current_action_ring()
                .setups
                .contains_key("Esports Copy")
        );
    });
}

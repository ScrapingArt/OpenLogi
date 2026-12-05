//! Eight-slot Actions Ring editor for the active device.

mod action_icons;
mod editor;

use std::cell::Cell;
use std::rc::Rc;

use crate::ui::theme::FocusRingStyle as _;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window, div, prelude::FluentBuilder as _, px, rgb, svg,
};
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::{
    Icon, IconName, Selectable as _, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::InputState,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use openlogi_core::binding::{
    ActionRingConfig, ActionRingEntry, ActionRingIcon, ActionRingLayout, ActionRingSetupError,
    ActionRingSize, ActionRingSlot, DEFAULT_SETUP_NAME,
};
use openlogi_ui::action_icons::RING_CANCEL_ICON;

use self::action_icons::action_icon_path;
use self::editor::{PowerUserInputs, action_library};
use crate::features::keyboard::editors::{PowerUserKind, text_editor_placeholder};
use crate::state::{AppState, StateEvent, StateEvents};
use crate::ui::action::localized_action_label;
use crate::ui::components::{
    Toggle, control_button, control_input, save_cancel_footer, stacked_row, toggle_row,
};
use crate::ui::theme::{self, Palette, PressableStyle as _, SelectableStyle as _, Typography as _};

/// Stateful Actions Ring editor. Ring configuration itself lives in
/// [`AppState`]; this entity owns selection and editor input state.
pub struct ActionRingPanel {
    focus_handle: FocusHandle,
    selected_slot: ActionRingSlot,
    application_input: Option<Entity<InputState>>,
    shortcut_input: Option<Entity<InputState>>,
    type_text_input: Option<Entity<InputState>>,
    applescript_input: Option<Entity<InputState>>,
    shell_command_input: Option<Entity<InputState>>,
    library_scroll: ScrollHandle,
    #[expect(dead_code, reason = "held to keep the AppState subscription alive")]
    state_obs: Subscription,
}

impl ActionRingPanel {
    /// Create the editor and repaint it after any config/device change.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let state_obs =
            AppState::repaint_on(cx, |event| matches!(event, StateEvent::BindingsChanged(_)));
        Self {
            focus_handle: cx.focus_handle(),
            selected_slot: ActionRingSlot::Top,
            application_input: None,
            shortcut_input: None,
            type_text_input: None,
            applescript_input: None,
            shell_command_input: None,
            library_scroll: ScrollHandle::new(),
            state_obs,
        }
    }

    /// Get-or-create the three Power User text inputs, split out of `render`
    /// to keep it under clippy's line budget.
    fn power_user_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PowerUserInputs {
        PowerUserInputs {
            type_text: editor_input(
                &mut self.type_text_input,
                text_editor_placeholder(PowerUserKind::TypeText),
                window,
                cx,
            ),
            applescript: editor_input(
                &mut self.applescript_input,
                text_editor_placeholder(PowerUserKind::RunAppleScript),
                window,
                cx,
            ),
            shell_command: editor_input(
                &mut self.shell_command_input,
                text_editor_placeholder(PowerUserKind::RunShellCommand),
                window,
                cx,
            ),
        }
    }
}

impl Focusable for ActionRingPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ActionRingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let (ring, layout) = action_ring_editor_state(cx);
        let active_setup = AppState::try_read(cx)
            .and_then(|state| state.editing_action_ring_setup().map(str::to_string));
        let haptics_supported = current_device_supports_haptics(cx);
        let application_input = editor_input(
            &mut self.application_input,
            tr!("action_ring.application_folder_path_or_url"),
            window,
            cx,
        );
        let shortcut_input = editor_input(
            &mut self.shortcut_input,
            tr!("action_ring.shortcut_e_g_cmd_plus_shift_plus_p"),
            window,
            cx,
        );
        let power_user = self.power_user_inputs(window, cx);
        let view = cx.entity();

        v_flex()
            .w_full()
            .gap_4()
            .tab_group()
            .track_focus(&self.focus_handle)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_subheading()
                            .child(tr!("action_ring.actions_ring")),
                    )
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(tr!("action_ring.action_ring_description")),
                    ),
            )
            .child(setup_switcher_bar(&ring, active_setup.as_deref(), pal))
            .child(
                // The editor wraps below the ring when the window is too narrow
                // for both, rather than clipping them. The ring's own switches
                // sit under it, beside the taller editor, so the page fits one
                // screen at the larger interface scales.
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_start()
                    .justify_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_none()
                            .w(px(PREVIEW_SIZE))
                            .gap_4()
                            .child(ring_preview(&layout, self.selected_slot, &view, pal))
                            .child(ring_switches(&ring, haptics_supported, pal, cx)),
                    )
                    .child(action_library(
                        self.selected_slot,
                        layout.slots.get(&self.selected_slot),
                        &application_input,
                        &shortcut_input,
                        &power_user,
                        &self.library_scroll,
                        pal,
                    )),
            )
    }
}

/// The settings that apply to the whole ring: whether a button press opens
/// it, its size, and its haptics on a device that has them.
fn ring_switches(
    ring: &ActionRingConfig,
    haptics_supported: bool,
    pal: Palette,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_3()
        .child(toggle_row(
            "ring-enabled-row",
            pal,
            tr!("action_ring.enable_ring"),
            tr!("action_ring.open_at_the_current_cursor_position"),
            Toggle::new("ring-enabled-toggle")
                .selected(ring.enabled)
                .on_change(|enabled, _, cx| {
                    AppState::apply(cx, |state| state.commit_action_ring_enabled(*enabled));
                }),
        ))
        // Three segments beside the caption leave it a few words per line in
        // this column, so the segment goes under the text instead.
        .child(stacked_row(
            "ring-size-row",
            pal,
            tr!("action_ring.ring_size"),
            tr!("action_ring.ring_size_description"),
            size_segment(ring.size, cx),
        ))
        .when(haptics_supported, |switches| {
            switches.child(toggle_row(
                "ring-haptics-row",
                pal,
                tr!("action_ring.haptic_feedback"),
                tr!("action_ring.action_ring_haptic_description"),
                Toggle::new("ring-haptics-toggle")
                    .selected(ring.haptics)
                    .on_change(|haptics, _, cx| {
                        AppState::apply(cx, |state| state.commit_action_ring_haptics(*haptics));
                    }),
            ))
        })
}

fn action_ring_editor_state(cx: &Context<ActionRingPanel>) -> (ActionRingConfig, ActionRingLayout) {
    AppState::try_read(cx).map_or_else(
        || {
            let ring = ActionRingConfig::default();
            let layout = ring.default.clone();
            (ring, layout)
        },
        |state| {
            let ring = state.current_action_ring();
            let layout = state.current_action_ring_layout();
            (ring, layout)
        },
    )
}

fn editor_input(
    state: &mut Option<Entity<InputState>>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<ActionRingPanel>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    let state = state
        .get_or_insert_with(|| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.clone()))
        })
        .clone();
    // Callers pass a per-render `tr!` string, so a cached input follows a live
    // language switch instead of keeping the placeholder it was built with.
    crate::ui::components::localize_placeholder(&state, placeholder, window, cx);
    state
}

/// Small / Medium / Large. Each button commits its own size: the group's own
/// `on_click` hears only pointer clicks, so Enter and Space on a focused
/// segment would not reach it.
fn size_segment(current: ActionRingSize, cx: &App) -> ButtonGroup {
    ButtonGroup::new("ring-size")
        .outline()
        .children(ActionRingSize::ALL.map(|size| {
            let (id, label) = match size {
                ActionRingSize::Small => ("ring-size-small", tr!("action_ring.size_small")),
                ActionRingSize::Medium => ("ring-size-medium", tr!("action_ring.size_medium")),
                ActionRingSize::Large => ("ring-size-large", tr!("action_ring.size_large")),
            };
            Button::new(id)
                .label(label)
                .selected(current == size)
                .selected_segment(current == size, cx)
                .on_click(move |_, _, cx| {
                    AppState::apply(cx, |state| state.commit_action_ring_size(size));
                })
        }))
}

fn current_device_supports_haptics(cx: &Context<ActionRingPanel>) -> bool {
    AppState::try_read(cx).is_some_and(|state| {
        state
            .current_record()
            .is_some_and(|record| record.capabilities_or_presumed().haptic_feedback)
    })
}

const PREVIEW_SIZE: f32 = 320.0;
const PREVIEW_RADIUS: f32 = 106.0;
const PREVIEW_SLOT_SIZE: f32 = 50.0;

fn ring_preview(
    layout: &ActionRingLayout,
    selected_slot: ActionRingSlot,
    view: &Entity<ActionRingPanel>,
    pal: Palette,
) -> impl IntoElement {
    div()
        .relative()
        .flex_none()
        .size(px(PREVIEW_SIZE))
        .child(
            div()
                .absolute()
                .left(px(24.0))
                .top(px(24.0))
                .size(px(PREVIEW_SIZE - 48.0))
                .rounded_full()
                .border_1()
                .border_color(pal.border)
                .bg(pal.panel),
        )
        .child(
            div()
                .absolute()
                .left(px(PREVIEW_SIZE / 2.0 - 24.0))
                .top(px(PREVIEW_SIZE / 2.0 - 24.0))
                .size(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(pal.muted)
                // An `svg` paints only with its own text colour.
                .child(
                    svg()
                        .path(RING_CANCEL_ICON)
                        .size(px(20.0))
                        .flex_none()
                        .text_color(pal.text_muted),
                ),
        )
        .children(ActionRingSlot::ALL.into_iter().map(|slot| {
            slot_button(
                slot,
                layout.slots.get(&slot),
                selected_slot == slot,
                view,
                pal,
            )
        }))
}

fn slot_button(
    slot: ActionRingSlot,
    entry: Option<&ActionRingEntry>,
    selected: bool,
    view: &Entity<ActionRingPanel>,
    pal: Palette,
) -> impl IntoElement {
    let index = slot.index();
    let (left, top) = slot.placement(PREVIEW_SIZE, PREVIEW_RADIUS, PREVIEW_SLOT_SIZE);
    let label = entry.map_or_else(
        || tr!("action_ring.empty_slot").to_string(),
        |entry| entry_caption(entry).to_string(),
    );
    let icon_path = entry.map(|entry| {
        entry.custom_icon().map_or_else(
            || action_icon_path(entry.action()),
            ActionRingIcon::asset_path,
        )
    });
    let accessible_label = label.clone();
    let selected_view = view.clone();

    BaseButton::new(("action-ring-slot", index))
        .selected(selected)
        .absolute()
        .left(px(left))
        .top(px(top))
        .size(px(PREVIEW_SLOT_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_2()
        .border_color(if selected {
            rgb(theme::ACCENT_BLUE).into()
        } else {
            pal.border
        })
        .bg(if selected {
            theme::accent_tint()
        } else {
            pal.control
        })
        .text_color(if selected {
            pal.text_primary
        } else {
            pal.text_muted
        })
        .cursor_pointer()
        .accessibility_label(accessible_label)
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .when_some(icon_path, |button, path| {
            button.child(svg().path(path).size(px(20.0)).text_color(if selected {
                pal.text_primary
            } else {
                pal.text_muted
            }))
        })
        .when(icon_path.is_none(), |button| {
            button.child(Icon::new(IconName::Plus).size_4())
        })
        .pressable_fill(selected, pal)
        .focus_visible(move |style| style.focus_ring(pal))
        .on_click(move |_, _, cx| {
            selected_view.update(cx, |panel, cx| {
                panel.selected_slot = slot;
                cx.notify();
            });
        })
}

/// The name a populated slot shows in the preview: the label the user gave it,
/// verbatim, or its action's localized name. The agent makes the same choice
/// for the ring itself, so the preview and the ring name a slot alike.
fn entry_caption(entry: &ActionRingEntry) -> SharedString {
    entry.custom_label().map_or_else(
        || localized_action_label(entry.action()),
        |label| SharedString::from(label.to_owned()),
    )
}

fn setup_switcher_bar(
    ring: &ActionRingConfig,
    active_setup: Option<&str>,
    pal: Palette,
) -> impl IntoElement {
    let selected_custom_setup = active_setup
        .filter(|name| *name != DEFAULT_SETUP_NAME && ring.setup(Some(name)).is_some())
        .map(str::to_string);
    let is_default_selected = selected_custom_setup.is_none();

    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .px_4()
        .py_2()
        .child(
            div()
                .flex_none()
                .text_body()
                .text_color(pal.text_muted)
                .child(tr!("action_ring.setups")),
        )
        .child(
            h_flex()
                .id("action-ring:setups-scroll")
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1()
                .overflow_x_scroll()
                .child(
                    setup_tab(
                        "action-ring:setup:default",
                        tr!("common.default"),
                        is_default_selected,
                        pal,
                    )
                    .on_click(|_, _, cx| {
                        AppState::apply(cx, |state| state.set_editing_action_ring_setup(None));
                    }),
                )
                .children(custom_setup_tabs(
                    ring,
                    selected_custom_setup.as_deref(),
                    pal,
                ))
                .child(
                    control_button("action-ring:add-setup")
                        .debug_selector(|| "action-ring:add-setup".into())
                        .ghost()
                        .icon(IconName::Plus)
                        .tooltip(tr!("action_ring.new_setup"))
                        .on_click(|_, window, cx| {
                            open_new_setup_dialog(window, cx);
                        }),
                ),
        )
        .when_some(selected_custom_setup, |row, setup_name| {
            row.child(setup_options_menu(setup_name))
        })
}

fn custom_setup_tabs(
    ring: &ActionRingConfig,
    active_setup: Option<&str>,
    pal: Palette,
) -> Vec<BaseButton> {
    let active = active_setup.map(str::to_string);
    ring.setups
        .keys()
        .cloned()
        .map(move |name| {
            let selected = active.as_deref() == Some(&name);
            let setup_name = name.clone();
            setup_tab(
                format!("action-ring:setup:custom:{name}"),
                name,
                selected,
                pal,
            )
            .on_click(move |_, _, cx| {
                AppState::apply(cx, |state| {
                    state.set_editing_action_ring_setup(Some(setup_name.clone()))
                });
            })
        })
        .collect()
}

fn setup_tab(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    pal: Palette,
) -> BaseButton {
    let id: SharedString = id.into();
    let selector = id.clone();
    let label = label.into();
    BaseButton::new(id)
        .debug_selector(move || selector.to_string())
        .role(Role::Tab)
        .selected(selected)
        .accessibility_label(label.clone())
        .aria_selected(selected)
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .h(px(theme::CONTROL_H))
        .px_2p5()
        .rounded(pal.control_radius)
        .cursor_pointer()
        .text_body()
        .text_color(pal.text_primary)
        .selected_fill(selected)
        .pressable_fill(selected, pal)
        .focus_visible(move |tab| tab.focus_ring(pal))
        .child(label)
}

fn setup_options_menu(setup_name: String) -> impl IntoElement {
    control_button("action-ring:setup-options")
        .debug_selector(|| "action-ring:setup-options".into())
        .ghost()
        .label(tr!("action_ring.setup_options"))
        .icon(IconName::ChevronDown)
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            let rename_name = setup_name.clone();
            let dup_name = setup_name.clone();
            let delete_name = setup_name.clone();
            menu.label(setup_name.clone())
                .item(
                    PopupMenuItem::element(|_, _| {
                        div()
                            .debug_selector(|| "action-ring:setup-options:rename".into())
                            .w_full()
                            .child(tr!("action_ring.rename_setup_dialog"))
                    })
                    .on_click(move |_, window, cx| {
                        let name = rename_name.clone();
                        window.defer(cx, move |window, cx| {
                            open_rename_setup_dialog(window, cx, &name);
                        });
                    }),
                )
                .item(
                    PopupMenuItem::element(|_, _| {
                        div()
                            .debug_selector(|| "action-ring:setup-options:duplicate".into())
                            .w_full()
                            .child(tr!("action_ring.duplicate_setup_dialog"))
                    })
                    .on_click(move |_, window, cx| {
                        let name = dup_name.clone();
                        window.defer(cx, move |window, cx| {
                            open_duplicate_setup_dialog(window, cx, Some(&name));
                        });
                    }),
                )
                .item(
                    PopupMenuItem::element(|_, _| {
                        div()
                            .debug_selector(|| "action-ring:setup-options:delete".into())
                            .w_full()
                            .child(tr!("action_ring.delete_setup_dialog"))
                    })
                    .on_click(move |_, window, cx| {
                        let name = delete_name.clone();
                        window.defer(cx, move |window, cx| {
                            open_delete_setup_dialog(window, cx, &name);
                        });
                    }),
                )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupNameCheck {
    Valid,
    Empty,
    AlreadyExists,
}

fn check_setup_name(
    ring: &ActionRingConfig,
    name: &str,
    current_name: Option<&str>,
) -> SetupNameCheck {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        SetupNameCheck::Empty
    } else if current_name == Some(trimmed) {
        SetupNameCheck::Valid
    } else if trimmed == DEFAULT_SETUP_NAME || ring.setups.contains_key(trimmed) {
        SetupNameCheck::AlreadyExists
    } else {
        SetupNameCheck::Valid
    }
}

fn open_setup_name_dialog(
    window: &mut Window,
    cx: &mut App,
    title: SharedString,
    initial_value: Option<String>,
    current_name: Option<String>,
    on_commit: impl Fn(&mut AppState, &str) -> Result<StateEvents, ActionRingSetupError> + 'static,
) {
    let input = cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder(tr!("action_ring.setup_name"));
        if let Some(value) = initial_value {
            input.set_value(value, window, cx);
        }
        input
    });
    let tried = Rc::new(Cell::new(false));
    let on_commit = Rc::new(on_commit);
    window.open_dialog(cx, move |dialog, window, cx| {
        input.update(cx, |input, cx| input.focus(window, cx));
        let pal = theme::palette(cx);
        let ring = AppState::try_read(cx)
            .map(AppState::current_action_ring)
            .unwrap_or_default();
        let name = input.read(cx).value();
        let check = check_setup_name(&ring, &name, current_name.as_deref());
        let error_caption = if tried.get() {
            match check {
                SetupNameCheck::Valid => None,
                SetupNameCheck::Empty => {
                    Some(("empty", tr!("action_ring.setup_name_cannot_be_empty")))
                }
                SetupNameCheck::AlreadyExists => {
                    Some(("exists", tr!("action_ring.setup_name_already_exists")))
                }
            }
        } else {
            None
        };
        dialog
            .w(px(400.))
            .title(title.clone())
            .child(v_flex().gap_2().child(control_input(&input)).when_some(
                error_caption,
                |flex, (kind, caption)| {
                    flex.child(
                        div()
                            .debug_selector(move || format!("action-ring:setup-name-error:{kind}"))
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(caption),
                    )
                },
            ))
            .footer(save_cancel_footer())
            .on_ok({
                let input = input.clone();
                let current_name = current_name.clone();
                let tried = tried.clone();
                let on_commit = on_commit.clone();
                move |_, window, cx| {
                    let ring = AppState::try_read(cx)
                        .map(AppState::current_action_ring)
                        .unwrap_or_default();
                    let name = input.read(cx).value();
                    if check_setup_name(&ring, &name, current_name.as_deref())
                        != SetupNameCheck::Valid
                    {
                        tried.set(true);
                        window.refresh();
                        return false;
                    }
                    let trimmed = name.trim().to_string();
                    let on_commit = on_commit.clone();
                    AppState::apply(cx, move |state| {
                        on_commit(state, &trimmed).unwrap_or_default()
                    });
                    true
                }
            })
    });
}

fn open_new_setup_dialog(window: &mut Window, cx: &mut App) {
    open_setup_name_dialog(
        window,
        cx,
        tr!("action_ring.new_setup"),
        None,
        None,
        AppState::create_action_ring_setup,
    );
}

fn open_rename_setup_dialog(window: &mut Window, cx: &mut App, old_name: &str) {
    let old = old_name.to_string();
    let old_for_commit = old.clone();
    open_setup_name_dialog(
        window,
        cx,
        tr!("action_ring.rename_setup"),
        Some(old.clone()),
        Some(old),
        move |state, trimmed| state.rename_action_ring_setup(&old_for_commit, trimmed),
    );
}

fn open_duplicate_setup_dialog(window: &mut Window, cx: &mut App, source: Option<&str>) {
    let source = source.map(str::to_string);
    let initial = source.as_ref().map(|src| format!("{src} Copy"));
    open_setup_name_dialog(
        window,
        cx,
        tr!("action_ring.duplicate_setup"),
        initial,
        None,
        move |state, trimmed| state.duplicate_action_ring_setup(source.as_deref(), trimmed),
    );
}

fn open_delete_setup_dialog(window: &mut Window, cx: &mut App, name: &str) {
    let name = name.to_string();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let name_for_ok = name.clone();
        alert
            .title(tr!("action_ring.delete_setup_question", name => name.clone()))
            .description(tr!("action_ring.delete_setup_description"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("action_ring.delete_setup"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_event, _window, cx| {
                AppState::apply(cx, |state| {
                    state
                        .delete_action_ring_setup(&name_for_ok)
                        .unwrap_or_default()
                });
                true
            })
    });
}

#[cfg(test)]
mod tests;

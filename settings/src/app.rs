// SPDX-License-Identifier: GPL-3.0-only

use crate::config::{load_config, update_config};
use cosmic::cosmic_config::Config;
use cosmic::cosmic_theme::palette::WithAlpha;
use cosmic::iced::clipboard::dnd::DndAction;
use cosmic::iced::clipboard::mime::{AllowedMimeTypes, AsMimeTypes};
use cosmic::iced::widget::rule;
use cosmic::iced::{Alignment, Length, Radius};
use cosmic::prelude::*;
use cosmic::theme;
use cosmic::widget::dnd_destination::dnd_destination_for_data;
use cosmic::widget::{
    self, ContextDrawer, Space, about, about::About, container, context_drawer, dropdown, menu,
    scrollable, settings, toggler,
};
use liblog::fl;
use liblog::{IMAGES, MenuItem, MenuItemType, MenuItems, PowerActionOption};
use rfd::FileDialog;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::Path;

const APP_ICON: &[u8] =
    include_bytes!("../../res/icons/hicolor/scalable/apps/dev.cappsy.CosmicExtAppletLogoMenu.svg");
const CONFIG_VER: u64 = 1;
const CONFIG_ID: &str = "dev.cappsy.CosmicExtAppletLogoMenu";
const MENU_ITEM_DND_MIME: &str = "application/x-logomenu-menu-item";
const DRAG_PREVIEW_WIDTH: f32 = 360.0;

fn card_style(theme: &cosmic::Theme, is_dragged: bool) -> cosmic::iced::widget::container::Style {
    let cosmic = theme.cosmic();
    let mut style = cosmic::iced::widget::container::Style {
        border: cosmic::iced::Border {
            radius: cosmic.radius_s().into(),
            ..Default::default()
        },
        ..Default::default()
    };
    if is_dragged {
        let mut tint = cosmic::iced::Color::from(cosmic.accent_color());
        tint.a = 0.1;
        style.background = Some(tint.into());
        style.border.color = cosmic.accent_color().into();
        style.border.width = 2.0;
    } else {
        style.background = Some(cosmic::iced::Color::from(cosmic.bg_component_color()).into());
    }
    style
}

fn divider_rule<'a>() -> Element<'a, Message> {
    widget::divider::horizontal::default()
        .class(theme::Rule::custom(|theme| {
            let divider_color = theme.cosmic().on_primary_component_color();
            rule::Style {
                color: cosmic::iced::Color::from_rgb(
                    divider_color.red,
                    divider_color.green,
                    divider_color.blue,
                ),
                snap: false,
                radius: Radius::new(0),
                fill_mode: rule::FillMode::Full,
            }
        }))
        .into()
}

fn menu_item_drag_preview(
    label: String,
    type_icon: &'static str,
    is_divider: bool,
) -> Element<'static, ()> {
    let content: Element<'static, ()> = if is_divider {
        widget::divider::horizontal::default()
            .width(Length::Fill)
            .into()
    } else {
        widget::row::with_capacity(2)
            .spacing(theme::spacing().space_xs)
            .align_y(Alignment::Center)
            .push(widget::icon::from_name(type_icon).size(24))
            .push(widget::text::body(label).width(Length::Fill))
            .into()
    };

    container(content)
        .padding(8)
        .width(Length::Fixed(DRAG_PREVIEW_WIDTH))
        .class(theme::Container::custom(|theme| card_style(theme, false)))
        .into()
}

#[derive(Clone, Debug)]
struct MenuItemDrag(usize);

impl AsMimeTypes for MenuItemDrag {
    fn available(&self) -> Cow<'static, [String]> {
        Cow::Owned(vec![MENU_ITEM_DND_MIME.to_string()])
    }

    fn as_bytes(&self, mime_type: &str) -> Option<Cow<'static, [u8]>> {
        (mime_type == MENU_ITEM_DND_MIME)
            .then(|| Cow::Owned((self.0 as u64).to_le_bytes().to_vec()))
    }
}

impl TryFrom<(Vec<u8>, String)> for MenuItemDrag {
    type Error = ();

    fn try_from((bytes, mime): (Vec<u8>, String)) -> Result<Self, Self::Error> {
        if mime != MENU_ITEM_DND_MIME {
            return Err(());
        }
        let bytes: [u8; 8] = bytes.try_into().map_err(|_| ())?;
        Ok(Self(u64::from_le_bytes(bytes) as usize))
    }
}

impl AllowedMimeTypes for MenuItemDrag {
    fn allowed() -> Cow<'static, [String]> {
        Cow::Owned(vec![MENU_ITEM_DND_MIME.to_string()])
    }
}

#[derive(Clone, Debug)]
pub enum DialogPage {
    EditItem(usize, MenuItem),
    RemoveItem(usize),
    ResetMenu,
}

pub struct AppModel {
    core: cosmic::Core,
    context_page: ContextPage,
    key_binds: HashMap<menu::KeyBind, MenuAction>,
    config: Config,
    dialog_pages: VecDeque<DialogPage>,
    about_page: About,

    logo_options: Vec<String>,
    selected_logo_idx: Option<usize>,
    selected_logo_name: String,
    custom_logo_active: bool,
    custom_logo_path: String,
    menu_items: Vec<MenuItem>,
    menu_types: Vec<MenuItemType>,
    menu_type_labels: Vec<String>,
    power_actions: Vec<PowerActionOption>,
    power_action_labels: Vec<String>,
    dragging_item: Option<usize>,
    drag_origin: Option<Vec<MenuItem>>,
}

#[derive(Debug, Clone)]
pub enum Message {
    ToggleContextPage(ContextPage),
    UpdateLogo(usize),
    ToggleCustomLogo(bool),
    UpdateCustomLogo,
    AddItem(MenuItemType),
    SaveItem(usize, MenuItem),
    RemoveItem(usize),
    DragStart(usize),
    DragEnter(usize),
    DragCancel,
    DragEnd,
    ResetMenu,
    DialogUpdate(DialogPage),
    DialogCancel,
    DialogEditItem(usize, MenuItem),
    DialogRemoveItem(usize),
    DialogResetMenu,
    OpenUrl(String),
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "dev.cappsy.CosmicExtAppletLogoMenu.Settings";

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(
        core: cosmic::Core,
        _flags: Self::Flags,
    ) -> (Self, Task<cosmic::Action<Self::Message>>) {
        // Get the current logo, with fallbacks to the default
        let default_logo = String::from("Cosmic (Symbolic)");
        let config_logo = match load_config("logo", CONFIG_VER) {
            Some(val) => val,
            None => default_logo.to_owned(),
        };
        let selected_logo_name = if IMAGES.contains_key(&config_logo) {
            config_logo
        } else {
            default_logo
        };

        // Break out logos into options for setting
        let mut logo_options = vec![];
        let images_iter = &IMAGES;
        for (key, _value) in images_iter {
            logo_options.push(key.to_string());
        }
        logo_options.sort();
        let selected_logo_idx = logo_options.iter().position(|n| n == &selected_logo_name);

        // Load in menu items from settings
        let menu_items = get_menu_items();

        // get custom logo status and path
        let custom_logo_active = load_config("custom_logo_active", CONFIG_VER).unwrap_or_default();
        let custom_logo_path = load_config("custom_logo_path", CONFIG_VER).unwrap_or_default();

        let menu_types = vec![MenuItemType::LaunchAction, MenuItemType::PowerAction];
        let menu_type_labels: Vec<String> =
            menu_types.iter().map(|t| t.as_localized_string()).collect();

        let power_actions = vec![
            PowerActionOption::Lock,
            PowerActionOption::Logout,
            PowerActionOption::Suspend,
            PowerActionOption::Restart,
            PowerActionOption::Shutdown,
        ];
        let power_action_labels: Vec<String> = power_actions
            .iter()
            .map(|t| t.as_localized_string())
            .collect();

        let mut app = AppModel {
            core,
            context_page: ContextPage::default(),
            key_binds: HashMap::new(),
            config: Config::new(CONFIG_ID, CONFIG_VER).unwrap(),
            dialog_pages: VecDeque::new(),
            about_page: build_about(),
            logo_options,
            selected_logo_idx,
            selected_logo_name,
            menu_items,
            custom_logo_active,
            custom_logo_path,
            menu_types,
            menu_type_labels,
            power_actions,
            power_action_labels,
            dragging_item: None,
            drag_origin: None,
        };

        let command = app.update_title();
        (app, command)
    }

    fn header_start(&self) -> Vec<Element<'_, Self::Message>> {
        let menu_bar = menu::bar(vec![menu::Tree::with_children(
            menu::root(fl!("view")).apply(Element::from),
            menu::items(
                &self.key_binds,
                vec![menu::Item::Button(fl!("about"), None, MenuAction::About)],
            ),
        )]);

        vec![menu_bar.into()]
    }

    fn context_drawer(&self) -> ContextDrawer<'_, Self::Message> {
        match self.context_page {
            ContextPage::About => context_drawer(
                about(&self.about_page, |s| Message::OpenUrl(s.to_string())),
                Message::ToggleContextPage(ContextPage::About),
            )
            .title("About"),
        }
    }

    fn view(&self) -> Element<'_, Self::Message> {
        //  Get theme info
        let theme = cosmic::theme::active();
        let padding = if self.core.is_condensed() {
            theme.cosmic().space_s()
        } else {
            theme.cosmic().space_l()
        };

        // Start container
        let mut page_content = widget::column([])
            .padding(0.)
            .width(Length::Fill)
            .align_x(Alignment::Start);

        // Title
        page_content = page_content.push(
            widget::row([]).push(
                widget::column([])
                    .push(widget::text::title3(fl!("app-title")))
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            ),
        );
        page_content = page_content.push(Space::new().height(padding));

        // Set currently selected logo
        let logo_widget = if self.custom_logo_active && Path::new(&self.custom_logo_path).exists() {
            widget::svg(widget::svg::Handle::from_path(&self.custom_logo_path))
                .symbolic(false)
                .width(150)
        } else {
            let logo_bytes = IMAGES[&self.selected_logo_name];
            widget::svg(widget::svg::Handle::from_memory(logo_bytes.0))
                .symbolic(logo_bytes.1)
                .width(150)
        };

        // Display logo header
        page_content = page_content.push(
            widget::row([]).push(
                widget::column([])
                    .push(logo_widget)
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            ),
        );
        page_content = page_content.push(Space::new().height(padding));

        // Menu settings
        let mut menu_settings = settings::section().add({
            Element::from(
                settings::item::builder(fl!("use-custom-logo"))
                    .control(toggler(self.custom_logo_active).on_toggle(Message::ToggleCustomLogo)),
            )
        });
        if self.custom_logo_active {
            menu_settings = menu_settings.add(
                settings::item::builder(if !&self.custom_logo_path.is_empty() {
                    self.custom_logo_path.clone()
                } else {
                    fl!("custom-logo")
                })
                .description(fl!("custom-logo-tooltip"))
                .control(
                    widget::button::standard(fl!("select-custom-logo"))
                        .on_press(Message::UpdateCustomLogo),
                ),
            );
        } else {
            menu_settings =
                menu_settings.add(settings::item::builder(fl!("logo")).control(dropdown(
                    &self.logo_options,
                    self.selected_logo_idx,
                    Message::UpdateLogo,
                )))
        }

        page_content = page_content.push(menu_settings);
        page_content = page_content.push(Space::new().height(padding));

        // Add buttons
        page_content = page_content.push(
            container(
                widget::row::with_capacity(3)
                    .push(
                        widget::button::suggested(fl!("add-menu-item"))
                            .on_press(Message::AddItem(MenuItemType::LaunchAction))
                            .apply(Element::from),
                    )
                    .push(
                        widget::button::standard(fl!("add-divider"))
                            .on_press(Message::AddItem(MenuItemType::Divider))
                            .apply(Element::from),
                    )
                    .push(
                        widget::button::destructive(fl!("reset-to-default"))
                            .on_press(Message::DialogResetMenu)
                            .apply(Element::from),
                    )
                    .spacing(10)
                    .apply(Element::from),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
        page_content = page_content.push(Space::new().height(15));

        // Menu builder
        let mut menu_item_controls = widget::column::with_capacity(self.menu_items.len())
            .spacing(theme::spacing().space_xxs);
        let menu_items = &self.menu_items;

        for (i, menu_item) in menu_items.iter().enumerate() {
            let is_dragged = self.dragging_item == Some(i);
            let is_divider = menu_item.item_type() == MenuItemType::Divider;
            let type_icon = match menu_item.item_type() {
                MenuItemType::LaunchAction => "utilities-terminal-symbolic",
                MenuItemType::PowerAction => "system-shutdown-symbolic",
                _ => "",
            };
            let label = menu_item.label();
            let drag_label = label.clone().unwrap_or_default();

            let content: Element<'_, Message> = if is_dragged {
                Space::new().height(Length::Fixed(32.0)).into()
            } else {
                let mut content = widget::row::with_capacity(5)
                    .spacing(theme::spacing().space_xs)
                    .align_y(Alignment::Center)
                    .push(
                        widget::icon::from_name("grip-lines-symbolic")
                            .symbolic(true)
                            .size(16),
                    );

                if !is_divider {
                    content = content.push(widget::icon::from_name(type_icon).size(24));
                }

                content = content.push(match label {
                    Some(label) => {
                        let mut label_string = label;
                        let command_string = menu_item.command().unwrap_or_default();

                        if !command_string.is_empty() {
                            label_string.push_str("   ::   ");
                            label_string.push_str(&command_string);
                        }

                        Element::from(widget::text::body(label_string).width(Length::Fill))
                    }
                    None => container(divider_rule())
                        .width(Length::Fill)
                        .padding([0, 10])
                        .into(),
                });

                if let Some(keybind) = menu_item.keybind() {
                    content = content.push(
                        widget::text::body(keybind.to_uppercase().to_string()).class(
                            theme::Text::Color(
                                theme::active()
                                    .cosmic()
                                    .on_bg_component_color()
                                    .with_alpha(0.75)
                                    .into(),
                            ),
                        ),
                    );
                }

                if menu_item.item_type() != MenuItemType::Divider {
                    content = content.push(
                        widget::button::icon(widget::icon::from_name("edit-symbolic"))
                            .on_press_maybe(match menu_item.item_type() {
                                MenuItemType::Divider => None,
                                _ => Some(Message::DialogEditItem(i, menu_item.clone())),
                            }),
                    );
                }

                content
                    .push(
                        widget::button::icon(widget::icon::from_name("edit-delete-symbolic"))
                            .on_press(Message::DialogRemoveItem(i)),
                    )
                    .into()
            };

            let card =
                container(content)
                    .padding(8)
                    .width(Length::Fill)
                    .class(theme::Container::custom(move |theme| {
                        card_style(theme, is_dragged)
                    }));
            let card = widget::mouse_area(card).interaction(if is_dragged {
                cosmic::iced::mouse::Interaction::Grabbing
            } else {
                cosmic::iced::mouse::Interaction::Grab
            });

            let drag_source = widget::dnd_source::<Message, MenuItemDrag>(card)
                .action(DndAction::Move)
                .drag_content(move || MenuItemDrag(i))
                .drag_icon(move |_| {
                    let preview = menu_item_drag_preview(drag_label.clone(), type_icon, is_divider);
                    let state = preview.as_widget().state();
                    (preview, state, cosmic::iced::Vector::new(0.0, 0.0))
                })
                .on_start(Some(Message::DragStart(i)))
                .on_finish(Some(Message::DragEnd))
                .on_cancel(Some(Message::DragCancel));

            let drop_target =
                dnd_destination_for_data::<MenuItemDrag, Message>(drag_source, |_, _| {
                    Message::DragEnd
                })
                .on_enter(move |_, _, _| Message::DragEnter(i));

            menu_item_controls = menu_item_controls.push(cosmic::Element::from(drop_target));
        }
        page_content = page_content.push(menu_item_controls);
        page_content = page_content.push(Space::new().height(15));

        // TODO: This works for now but it needs to be moved away
        // from the view function so it only triggers when needed.
        update_config(
            self.config.clone(),
            "menu_items",
            MenuItems {
                items: self.menu_items.clone(),
            },
        );

        // Combine all elements to finished page
        let page_container = container(page_content)
            .max_width(600)
            .width(Length::Fill)
            .apply(container)
            .center_x(Length::Fill)
            .padding([0, padding]);

        // Display
        let content: Element<_> = scrollable(page_container).into();

        content
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        let dialog_page = self.dialog_pages.front()?;

        let dialog = match dialog_page {
            DialogPage::EditItem(i, menu_item) => {
                let label = menu_item.label().unwrap_or_default();
                let command = menu_item.command().unwrap_or_default();
                let keybind_text = menu_item
                    .keybind()
                    .map(|c| c.to_string())
                    .unwrap_or_default()
                    .to_uppercase();
                let item_type = menu_item.item_type();

                let type_input = {
                    let menu_types = self.menu_types.clone();
                    let selected_type = self
                        .menu_types
                        .iter()
                        .position(|&r| r == item_type)
                        .unwrap_or(0);
                    let menu_item = menu_item.clone();
                    let i = *i;

                    widget::container(
                        widget::row::with_capacity(2)
                            .push(
                                widget::text(fl!("type"))
                                    .align_y(Alignment::Center)
                                    .height(30)
                                    .width(120),
                            )
                            .push(
                                dropdown(
                                    &self.menu_type_labels,
                                    Some(selected_type),
                                    move |value| {
                                        let mut command = None;
                                        if menu_types[value] == MenuItemType::PowerAction {
                                            command = Some(String::from("Lock"));
                                        }
                                        Message::DialogUpdate(DialogPage::EditItem(
                                            i,
                                            MenuItem {
                                                item_type: menu_types[value],
                                                command,
                                                ..menu_item.clone()
                                            },
                                        ))
                                    },
                                )
                                .width(Length::Fill),
                            ),
                    )
                };

                let label_input = widget::container(
                    widget::row::with_capacity(2)
                        .push(
                            widget::text(fl!("label"))
                                .align_y(Alignment::Center)
                                .height(30)
                                .width(120),
                        )
                        .push(
                            widget::text_input("", label.clone())
                                .on_input(move |value| {
                                    Message::DialogUpdate(DialogPage::EditItem(
                                        *i,
                                        MenuItem {
                                            label: Some(value),
                                            ..menu_item.clone()
                                        },
                                    ))
                                })
                                .width(Length::Fill),
                        ),
                );

                let command_input = if item_type == MenuItemType::PowerAction {
                    let power_actions = self.power_actions.clone();
                    let selected_power_action = self
                        .power_actions
                        .iter()
                        .position(|r| *r.command() == command)
                        .unwrap_or(0);
                    let menu_item = menu_item.clone();
                    let i = *i;

                    widget::container(
                        widget::row::with_capacity(2)
                            .push(
                                widget::text(fl!("command"))
                                    .align_y(Alignment::Center)
                                    .height(30)
                                    .width(120),
                            )
                            .push(
                                dropdown(
                                    &self.power_action_labels,
                                    Some(selected_power_action),
                                    move |value| {
                                        Message::DialogUpdate(DialogPage::EditItem(
                                            i,
                                            MenuItem {
                                                command: Some(power_actions[value].command()),
                                                ..menu_item.clone()
                                            },
                                        ))
                                    },
                                )
                                .width(Length::Fill),
                            ),
                    )
                } else {
                    widget::container(
                        widget::row::with_capacity(2)
                            .push(
                                widget::text(fl!("command"))
                                    .align_y(Alignment::Center)
                                    .height(30)
                                    .width(120),
                            )
                            .push(
                                widget::text_input("", command.clone())
                                    .on_input(|value| {
                                        Message::DialogUpdate(DialogPage::EditItem(
                                            *i,
                                            MenuItem {
                                                command: Some(value),
                                                ..menu_item.clone()
                                            },
                                        ))
                                    })
                                    .width(Length::Fill),
                            ),
                    )
                };

                let keybind_taken = menu_item.keybind().is_some_and(|key| {
                    self.menu_items.iter().enumerate().any(|(j, other)| {
                        j != *i
                            && other
                                .keybind()
                                .is_some_and(|k| k.eq_ignore_ascii_case(&key))
                    })
                });

                let keybind_input = widget::container(
                    widget::row::with_capacity(2)
                        .push(
                            widget::text(fl!("keybind"))
                                .align_y(Alignment::Center)
                                .height(30)
                                .width(120),
                        )
                        .push(
                            widget::text_input("", keybind_text)
                                .on_input(move |value| {
                                    Message::DialogUpdate(DialogPage::EditItem(
                                        *i,
                                        MenuItem {
                                            keybind: value
                                                .chars()
                                                .last()
                                                .filter(|c| c.is_alphanumeric()),
                                            ..menu_item.clone()
                                        },
                                    ))
                                })
                                .width(Length::Fill),
                        ),
                );

                // validation
                let complete_maybe = if label.is_empty() || keybind_taken {
                    None
                } else {
                    Some(Message::SaveItem(*i, menu_item.clone()))
                };

                let save_button = widget::button::suggested(fl!("save"))
                    .on_press_maybe(complete_maybe)
                    .apply(Element::from);

                let cancel_button =
                    widget::button::standard(fl!("cancel")).on_press(Message::DialogCancel);

                let mut dialog = widget::dialog()
                    .title(fl!("edit-menu-item"))
                    .control(
                        widget::ListColumn::default()
                            .add(type_input)
                            .add(label_input)
                            .add(command_input)
                            .add(keybind_input),
                    )
                    .primary_action(save_button)
                    .secondary_action(cancel_button);

                if keybind_taken {
                    dialog = dialog.tertiary_action(widget::text::caption(fl!("keybind-in-use")));
                }

                dialog.apply(Element::from)
            }

            DialogPage::RemoveItem(i) => widget::dialog()
                .title(fl!("remove-item"))
                .primary_action(
                    widget::button::suggested(fl!("remove")).on_press(Message::RemoveItem(*i)),
                )
                .secondary_action(
                    widget::button::standard(fl!("cancel")).on_press(Message::DialogCancel),
                )
                .apply(Element::from),

            DialogPage::ResetMenu => widget::dialog()
                .title(fl!("reset-to-default"))
                .primary_action(
                    widget::button::destructive(fl!("reset")).on_press(Message::ResetMenu),
                )
                .secondary_action(
                    widget::button::standard(fl!("cancel")).on_press(Message::DialogCancel),
                )
                .apply(Element::from),
        };

        Some(dialog)
    }

    fn update(&mut self, message: Self::Message) -> Task<cosmic::Action<Self::Message>> {
        match message {
            Message::OpenUrl(url) => match open::that_detached(&url) {
                Ok(_) => (),
                Err(err) => eprintln!("Failed to open URL: {err}"),
            },

            Message::ToggleContextPage(context_page) => {
                if self.context_page == context_page {
                    self.core.toggle_show_context();
                } else {
                    self.context_page = context_page;
                    self.core.set_show_context(true);
                }
            }

            Message::UpdateLogo(logo) => {
                self.selected_logo_name = self.logo_options[logo].clone();
                self.selected_logo_idx = Some(logo);

                update_config(self.config.clone(), "logo", &self.selected_logo_name);
            }

            Message::ToggleCustomLogo(toggle) => {
                self.custom_logo_active = toggle;

                update_config(
                    self.config.clone(),
                    "custom_logo_active",
                    &self.custom_logo_active,
                );
            }

            Message::UpdateCustomLogo => {
                let file = FileDialog::new()
                    .add_filter("svg", &["svg"])
                    .set_directory("~/")
                    .pick_file();

                if let Some(path) = file {
                    let path_string = path.to_str().unwrap_or("");
                    update_config(self.config.clone(), "custom_logo_path", &path_string);
                    self.custom_logo_path = path_string.to_owned();
                };
            }

            Message::AddItem(item_type) => {
                let new_item = MenuItem {
                    item_type,
                    label: match &item_type {
                        MenuItemType::LaunchAction => Some(fl!("new-launcher")),
                        _ => None,
                    },
                    command: match &item_type {
                        MenuItemType::LaunchAction => {
                            Some(String::from("cosmic-ext-logomenu-settings"))
                        }
                        _ => None,
                    },
                    keybind: None,
                };
                self.menu_items.splice(0..0, vec![new_item.clone()]);

                if item_type == MenuItemType::LaunchAction {
                    self.dialog_pages
                        .push_front(DialogPage::EditItem(0, new_item.clone()));
                }
            }

            Message::DialogUpdate(dialog_page) => {
                if !self.dialog_pages.is_empty() {
                    self.dialog_pages[0] = dialog_page;
                }
            }

            Message::DialogCancel => {
                self.dialog_pages.pop_front();
            }

            Message::DialogEditItem(i, menu_item) => {
                self.dialog_pages
                    .push_front(DialogPage::EditItem(i, menu_item));
            }

            Message::DialogRemoveItem(i) => {
                self.dialog_pages.push_front(DialogPage::RemoveItem(i));
            }

            Message::SaveItem(i, menu_item) => {
                self.menu_items[i] = menu_item;
                self.dialog_pages.pop_front();
            }

            Message::RemoveItem(i) => {
                self.menu_items.remove(i);
                self.dialog_pages.pop_front();
            }

            Message::DragStart(i) => {
                self.dragging_item = Some(i);
                self.drag_origin = Some(self.menu_items.clone());
            }

            Message::DragEnter(i) => {
                if let Some(from) = self.dragging_item
                    && from != i
                    && i < self.menu_items.len()
                {
                    let item = self.menu_items.remove(from);
                    self.menu_items.insert(i, item);
                    self.dragging_item = Some(i);
                }
            }

            Message::DragCancel => {
                if let Some(origin) = self.drag_origin.take() {
                    self.menu_items = origin;
                }
                self.dragging_item = None;
            }

            Message::DragEnd => {
                self.dragging_item = None;
                self.drag_origin = None;
            }

            Message::DialogResetMenu => {
                self.dialog_pages.push_front(DialogPage::ResetMenu);
            }

            Message::ResetMenu => {
                self.menu_items = MenuItems::default().items;
                self.dialog_pages.pop_front();
            }
        }
        Task::none()
    }
}

impl AppModel {
    pub fn update_title(&mut self) -> Task<cosmic::Action<Message>> {
        if let Some(id) = self.core.main_window_id() {
            self.set_window_title(fl!("app-title"), id)
        } else {
            Task::none()
        }
    }
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum ContextPage {
    #[default]
    About,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    About,
}

impl menu::action::MenuAction for MenuAction {
    type Message = Message;

    fn message(&self) -> Self::Message {
        match self {
            MenuAction::About => Message::ToggleContextPage(ContextPage::About),
        }
    }
}

pub fn get_menu_items() -> Vec<MenuItem> {
    let mut display_items = Vec::new();

    // Get the menu with a fallback to default if invalid or missing
    let config_menuitems: MenuItems = load_config("menu_items", CONFIG_VER).unwrap_or_default();

    for menuitem in config_menuitems.items {
        display_items.push(menuitem);
    }

    display_items
}

pub fn build_about() -> About {
    About::default()
        .developers([("Jonathan Capps", "cappsy@gmail.com")])
        .version(env!("CARGO_PKG_VERSION"))
        .name(fl!("app-title"))
        .icon(widget::icon::from_svg_bytes(APP_ICON).symbolic(false))
        .author("Jonathan Capps")
        .links([
            (fl!("repository"), env!("CARGO_PKG_REPOSITORY")),
            (
                fl!("contributors"),
                "https://github.com/cappsyco/cosmic-ext-applet-logomenu/graphs/contributors",
            ),
        ])
        .license(env!("CARGO_PKG_LICENSE"))
}

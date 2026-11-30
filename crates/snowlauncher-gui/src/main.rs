//! `snow-launcher`: Snow Launcher's window (v0.3, first step).
//!
//! It shows what `snowd` sees (over D-Bus), the house and how far
//! Battle.net got in starting (the doghouse's lights, one per stage, from
//! its log), and the library's games. "Open Battle.net"
//! and "Play" run off the window's thread and report with a toast. Layout rules from experiment E7: `adw::ToolbarView`, an
//! illustration that fails to load is simply not shown, and `adw::Clamp`
//! falls back to pixels when the desktop publishes no text DPI.

mod games;
mod images;
mod import_dialog;
mod preferences;
mod state;

use std::time::{Duration, Instant};

use relm4::adw::prelude::*;
use relm4::factory::FactoryVecDeque;
use relm4::{Component, ComponentParts, ComponentSender, RelmApp, adw, gtk};
use snowlauncher_wine::battlenet_logs::{newest_session_log, session_stage};
use snowlauncher_wine::daemon_client::query_async;
use snowlauncher_wine::game_icon::game_icon;
use snowlauncher_wine::house::{battlenet_pid, open_house, play_game, run_battlenet};
use snowlauncher_wine::library::{installed_games, known_product_codes};

use crate::games::GameRow;
use snowlauncher_core::install::InstallState;
use snowlauncher_core::installer::OFFICIAL_DOWNLOAD_PAGE;
use snowlauncher_wine::house::install_battlenet;
use snowlauncher_wine::installer_cache::choose_installer;
use snowlauncher_wine::user_service;

use crate::state::{
    BattlenetView, GameCard, House, Illustration, SessionTracker, SetupState, StatusRow,
    game_cards, house_text, install_text, open_message, play_message, read_house, setup_text,
    status_rows,
};

const APP_ID: &str = "io.github.ninjairocode.SnowLauncher";
const REFRESH_EVERY: Duration = Duration::from_secs(3);
/// Faster while Battle.net starts, so each light is seen.
const REFRESH_WHILE_STARTING: Duration = Duration::from_secs(1);
const STATUS_ROWS: usize = 4;
/// Games are read less often: it means reading Battle.net's logs.
const GAMES_EVERY: Duration = Duration::from_secs(30);

const EMPTY_SVG: &[u8] = include_bytes!("../../../data/illustrations/empty.svg");
const ERROR_SVG: &[u8] = include_bytes!("../../../data/illustrations/error.svg");
/// Snow, in full, beside the doghouse: the picture of "About".
const ABOUT_SVG: &[u8] = include_bytes!("../../../data/illustrations/about.svg");
/// The doghouse with 0 to 3 lights on.
const LIGHTS_SVG: [&[u8]; 4] = [
    include_bytes!("../../../data/illustrations/progress-0.svg"),
    include_bytes!("../../../data/illustrations/progress-1.svg"),
    include_bytes!("../../../data/illustrations/progress-2.svg"),
    include_bytes!("../../../data/illustrations/progress-3.svg"),
];

struct App {
    rows: Vec<StatusRow>,
    house: House,
    art: Illustrations,
    battlenet: BattlenetView,
    cards: Vec<GameCard>,
    games: FactoryVecDeque<GameRow>,
    /// An action is running: buttons are disabled until it ends.
    busy: bool,
    /// The house being set up by itself (first run).
    setup: Option<SetupState>,
    /// A newer Snow Launcher, found on GitHub (AppImage only).
    update: Option<snowlauncher_core::update::Release>,
    update_phase: UpdatePhase,
    /// Battle.net being installed from the window: last state and time.
    install: Option<(InstallState, Duration)>,
}

impl App {
    fn illustration(&self) -> Option<&gtk::gdk::Texture> {
        match self.text().0 {
            Illustration::Empty => self.art.empty.as_ref(),
            Illustration::Error => self.art.error.as_ref(),
            Illustration::Lights(on) => self.art.lights.get(on)?.as_ref(),
        }
    }

    fn text(&self) -> (Illustration, &'static str, String) {
        match (&self.house, &self.install, &self.setup) {
            (House::Missing, _, Some(setup)) => setup_text(setup),
            (House::NoBattlenet, Some((state, elapsed)), _) => install_text(state, *elapsed),
            _ => house_text(&self.house, self.battlenet),
        }
    }

    /// "Try Again" after the setup could not run or failed.
    fn offers_setup_retry(&self) -> bool {
        matches!(
            self.setup,
            Some(SetupState::Missing(_) | SetupState::Failed(_))
        )
    }

    /// Sets the house up by itself (first run), on a worker thread that
    /// sends each step back.
    fn start_setup(&mut self, sender: &ComponentSender<Self>) {
        if matches!(self.setup, Some(SetupState::Creating { .. })) {
            return;
        }
        self.setup = Some(SetupState::Creating {
            step: String::new(),
            number: 0,
            total: 0,
        });
        sender.spawn_command(|out| {
            use snowlauncher_wine::first_run::{FirstRunError, create_default_house};
            let result = create_default_house(|step, number, total| {
                out.emit(CommandOutput::SetupStep(step.to_string(), number, total));
            });
            out.emit(match result {
                // Said when it is not the kind Snow is tested with.
                Ok(runtime) => CommandOutput::SetupDone(
                    (!runtime.is_ge_proton()).then(|| runtime.name.clone()),
                ),
                Err(FirstRunError::Missing(missing)) => CommandOutput::SetupMissing(
                    missing.iter().map(|m| m.explain().to_owned()).collect(),
                ),
                Err(error) => CommandOutput::SetupFailed(error.to_string()),
            });
        });
    }

    /// Shows `cards` in the games list, rebuilding it only if it changed.
    fn set_cards(&mut self, cards: Vec<GameCard>) {
        if cards == self.cards {
            return;
        }
        let mut guard = self.games.guard();
        guard.clear();
        for card in &cards {
            guard.push_back(card.clone());
        }
        drop(guard);
        self.cards = cards;
    }

    /// "Install Battle.net" and the download page: only for a house
    /// without Battle.net, and not while installing.
    fn offers_install(&self) -> bool {
        self.house == House::NoBattlenet && !self.busy
    }

    /// Chooses a verified installer and installs Battle.net on a worker
    /// thread, sending each look at the installation back.
    fn install(&mut self, sender: &ComponentSender<Self>) {
        if !self.offers_install() {
            return;
        }
        self.busy = true;
        self.install = Some((
            InstallState::Installing { installed_bytes: 0 },
            Duration::ZERO,
        ));
        sender.spawn_command(|out| {
            let installer = match choose_installer(None) {
                Ok((path, _)) => path,
                Err(error) => {
                    out.emit(CommandOutput::InstallFailed(error.to_string()));
                    return;
                }
            };
            let result = install_battlenet(&installer, |state, elapsed| {
                out.emit(CommandOutput::Installing(*state, elapsed));
            });
            if let Err(error) = result {
                out.emit(CommandOutput::InstallFailed(error.to_string()));
            }
        });
    }

    fn update_title(&self) -> String {
        self.update.as_ref().map_or_else(String::new, |release| {
            let version = &release.version;
            match self.update_phase {
                UpdatePhase::Available => format!("Snow Launcher {version} is available"),
                UpdatePhase::Downloading => format!("Downloading Snow Launcher {version}…"),
                UpdatePhase::Installed => {
                    format!("Snow Launcher {version} is installed: restart to use it")
                }
            }
        })
    }

    fn update_button(&self) -> Option<&'static str> {
        match self.update_phase {
            UpdatePhase::Available => Some("Update"),
            UpdatePhase::Downloading => None,
            UpdatePhase::Installed => Some("Restart"),
        }
    }

    /// Downloads, checks and installs the update on a worker thread.
    fn install_update(&mut self, sender: &ComponentSender<Self>) {
        let Some(release) = self.update.clone() else {
            return;
        };
        self.update_phase = UpdatePhase::Downloading;
        sender.spawn_oneshot_command(move || {
            let result = match running_appimage() {
                Some(appimage) => {
                    snowlauncher_wine::update_install::install_update(&release, &appimage)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                }
                None => Err("Snow is not running from an AppImage".to_owned()),
            };
            CommandOutput::UpdateInstalled(result)
        });
    }

    /// The illustration's width in logical pixels.
    fn illustration_width(&self) -> i32 {
        self.illustration()
            .map_or(0, |texture| texture.width() / self.art.scale.max(1))
    }

    fn row_icon(&self, index: usize) -> &str {
        self.rows.get(index).map_or("", |row| row.icon)
    }

    /// The main button: open Battle.net, or bring back an open one.
    fn battlenet_button_label(&self) -> &'static str {
        if self.battlenet == BattlenetView::Closed {
            "Open Battle.net"
        } else {
            "Show Battle.net"
        }
    }

    fn battlenet_button_style(&self) -> &'static [&'static str] {
        if self.battlenet == BattlenetView::Closed {
            &["pill", "suggested-action"]
        } else {
            &["pill"]
        }
    }

    fn row_title(&self, index: usize) -> &str {
        self.rows.get(index).map_or("", |row| row.title)
    }

    fn row_value(&self, index: usize) -> &str {
        self.rows.get(index).map_or("", |row| row.value.as_str())
    }

    fn row_visible(&self, index: usize) -> bool {
        index < self.rows.len()
    }

    fn can_act(&self) -> bool {
        self.house.is_ready() && !self.busy
    }

    /// Runs `job` on a worker thread (playing may wait for Battle.net to
    /// log in); the result comes back as [`CommandOutput::ActionDone`].
    fn act(&mut self, job: Job, sender: &ComponentSender<Self>) {
        if !self.can_act() {
            return;
        }
        self.busy = true;
        sender.spawn_oneshot_command(move || {
            let house = open_house().map_err(|error| error.to_string());
            let message = match job {
                Job::OpenBattlenet => open_message(&house.and_then(|(_, runner)| {
                    run_battlenet(&runner, &[]).map_err(|error| error.to_string())
                })),
                Job::Play { name, code } => play_message(
                    &name,
                    &house.and_then(|(_, runner)| {
                        play_game(&runner, &code).map_err(|error| error.to_string())
                    }),
                ),
            };
            CommandOutput::ActionDone(message)
        });
    }
}

/// What a button asks for.
#[derive(Debug)]
enum Job {
    OpenBattlenet,
    Play { name: String, code: String },
}

#[derive(Debug)]
enum Msg {
    OpenBattlenet,
    Play(GameCard),
    /// The window's scale factor changed (e.g. moved to another monitor).
    Scale(i32),
    Preferences,
    About,
    /// The update banner's button: install, or restart into it.
    UpdateButton,
    InstallBattlenet,
    OpenDownloadPage,
    RetrySetup,
    /// Stop `snowd` and close the window. Battle.net stays open.
    QuitSnow,
    ImportGame,
    /// A game was imported: read the library again.
    RefreshGames,
}

#[derive(Debug)]
enum CommandOutput {
    Refreshed {
        rows: Vec<StatusRow>,
        house: House,
        battlenet: BattlenetView,
        /// `None`: not read this time, keep the current list.
        cards: Option<Vec<GameCard>>,
    },
    ActionDone(String),
    Installing(InstallState, Duration),
    InstallFailed(String),
    Games(Vec<GameCard>),
    SetupStep(String, usize, usize),
    SetupMissing(Vec<String>),
    SetupFailed(String),
    /// The Proton used, when it is not a GE-Proton.
    SetupDone(Option<String>),
    UpdateFound(Option<snowlauncher_core::update::Release>),
    UpdateInstalled(Result<(), String>),
    SnowdStarted(Result<user_service::ServiceUpdate, String>),
    SnowStopped(Result<(), String>),
}

#[relm4::component]
impl Component for App {
    type Init = ();
    type Input = Msg;
    type Output = ();
    type CommandOutput = CommandOutput;

    view! {
        adw::ApplicationWindow {
            set_title: Some("Snow Launcher"),
            set_default_size: (680, 820),

            #[wrap(Some)]
            set_content = &adw::ToolbarView {
                add_top_bar = &adw::HeaderBar {
                    pack_end = &gtk::MenuButton {
                        set_icon_name: "open-menu-symbolic",
                        set_tooltip_text: Some("Main menu"),
                        set_menu_model: Some(&main_menu()),
                    },
                },
                add_top_bar = &adw::Banner {
                    #[watch]
                    set_title: &model.update_title(),
                    #[watch]
                    set_button_label: model.update_button(),
                    #[watch]
                    set_revealed: model.update.is_some(),
                    connect_button_clicked => Msg::UpdateButton,
                },

                #[wrap(Some)]
                #[name = "toasts"]
                set_content = &adw::ToastOverlay {
                #[wrap(Some)]
                set_child = &gtk::ScrolledWindow {
                    set_hscrollbar_policy: gtk::PolicyType::Never,

                    #[name = "clamp"]
                    adw::Clamp {
                        set_maximum_size: 600,
                        set_tightening_threshold: 400,

                        gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 30,
                            set_margin_top: 12,
                            set_margin_bottom: 30,
                            set_margin_start: 18,
                            set_margin_end: 18,

                            // The house and Battle.net at a glance, with the
                            // one thing to do next.
                            gtk::Box {
                                set_orientation: gtk::Orientation::Vertical,
                                set_spacing: 6,

                                // The texture has `scale` times the pixels,
                                // to stay sharp, but GtkPicture takes its
                                // pixel size as its natural size: the clamp
                                // keeps it to its size in logical pixels.
                                adw::Clamp {
                                    set_unit: adw::LengthUnit::Px,
                                    #[watch]
                                    set_maximum_size: model.illustration_width(),
                                    #[watch]
                                    set_tightening_threshold: model.illustration_width(),
                                    set_margin_bottom: 12,
                                    #[watch]
                                    set_visible: model.illustration().is_some(),

                                    gtk::Picture {
                                        set_can_shrink: true,
                                        #[watch]
                                        set_paintable: model.illustration(),
                                    },
                                },
                                gtk::Label {
                                    add_css_class: "title-1",
                                    set_wrap: true,
                                    set_justify: gtk::Justification::Center,
                                    #[watch]
                                    set_label: model.text().1,
                                },
                                gtk::Label {
                                    add_css_class: "dim-label",
                                    set_wrap: true,
                                    set_justify: gtk::Justification::Center,
                                    #[watch]
                                    set_label: &model.text().2,
                                },
                                gtk::Button {
                                    set_halign: gtk::Align::Center,
                                    set_margin_top: 18,
                                    set_tooltip_text: Some("Open Battle.net in the house, or bring its window back"),
                                    #[watch]
                                    set_label: model.battlenet_button_label(),
                                    #[watch]
                                    set_css_classes: model.battlenet_button_style(),
                                    #[watch]
                                    set_visible: model.house.is_ready(),
                                    #[watch]
                                    set_sensitive: model.can_act(),
                                    connect_clicked => Msg::OpenBattlenet,
                                },
                                gtk::Button {
                                    set_label: "Try Again",
                                    set_halign: gtk::Align::Center,
                                    set_margin_top: 18,
                                    add_css_class: "pill",
                                    add_css_class: "suggested-action",
                                    #[watch]
                                    set_visible: model.offers_setup_retry(),
                                    connect_clicked => Msg::RetrySetup,
                                },
                                gtk::Box {
                                    set_orientation: gtk::Orientation::Horizontal,
                                    set_spacing: 12,
                                    set_halign: gtk::Align::Center,
                                    set_margin_top: 18,
                                    #[watch]
                                    set_visible: model.offers_install(),

                                    gtk::Button {
                                        set_label: "Install Battle.net",
                                        add_css_class: "suggested-action",
                                        add_css_class: "pill",
                                        set_tooltip_text: Some("Uses Blizzard's installer from Downloads, or the verified copy Snow kept"),
                                        connect_clicked => Msg::InstallBattlenet,
                                    },
                                    gtk::Button {
                                        set_label: "Open Download Page",
                                        add_css_class: "pill",
                                        set_tooltip_text: Some("Download the installer in the browser; Snow finds it in Downloads"),
                                        connect_clicked => Msg::OpenDownloadPage,
                                    },
                                },
                            },

                            adw::PreferencesGroup {
                                set_title: "Games",
                                #[watch]
                                set_visible: model.house.is_ready(),
                                #[wrap(Some)]
                                set_header_suffix = &gtk::Button {
                                    add_css_class: "flat",
                                    set_valign: gtk::Align::Center,
                                    set_tooltip_text: Some("Copy a game from another launcher (Lutris, Steam…) into Snow's library"),
                                    connect_clicked => Msg::ImportGame,

                                    adw::ButtonContent {
                                        set_icon_name: "list-add-symbolic",
                                        set_label: "Import",
                                    },
                                },

                                #[local_ref]
                                games_list -> gtk::ListBox {
                                    add_css_class: "boxed-list",
                                    set_selection_mode: gtk::SelectionMode::None,
                                    #[watch]
                                    set_sensitive: model.can_act(),
                                },
                            },

                            adw::PreferencesGroup {
                                set_title: "Status",

                                adw::ActionRow {
                                    set_use_markup: false,
                                    add_prefix = &gtk::Image {
                                        #[watch]
                                        set_icon_name: Some(model.row_icon(0)),
                                    },
                                    #[watch]
                                    set_title: model.row_title(0),
                                    #[watch]
                                    set_subtitle: model.row_value(0),
                                },
                                adw::ActionRow {
                                    set_use_markup: false,
                                    add_prefix = &gtk::Image {
                                        #[watch]
                                        set_icon_name: Some(model.row_icon(1)),
                                    },
                                    #[watch]
                                    set_title: model.row_title(1),
                                    #[watch]
                                    set_subtitle: model.row_value(1),
                                    #[watch]
                                    set_visible: model.row_visible(1),
                                },
                                adw::ActionRow {
                                    set_use_markup: false,
                                    add_prefix = &gtk::Image {
                                        #[watch]
                                        set_icon_name: Some(model.row_icon(2)),
                                    },
                                    #[watch]
                                    set_title: model.row_title(2),
                                    #[watch]
                                    set_subtitle: model.row_value(2),
                                    #[watch]
                                    set_visible: model.row_visible(2),
                                },
                                adw::ActionRow {
                                    set_use_markup: false,
                                    add_prefix = &gtk::Image {
                                        #[watch]
                                        set_icon_name: Some(model.row_icon(STATUS_ROWS - 1)),
                                    },
                                    #[watch]
                                    set_title: model.row_title(STATUS_ROWS - 1),
                                    #[watch]
                                    set_subtitle: model.row_value(STATUS_ROWS - 1),
                                    #[watch]
                                    set_visible: model.row_visible(STATUS_ROWS - 1),
                                },
                            },
                        },
                    },
                },
                },
            },
        }
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let games = FactoryVecDeque::builder()
            .launch(gtk::ListBox::default())
            .forward(sender.input_sender(), Msg::Play);
        let mut model = App {
            rows: Vec::new(),
            house: read_house(),
            art: Illustrations::render(root.scale_factor()),
            battlenet: BattlenetView::Closed,
            cards: Vec::new(),
            games,
            busy: false,
            install: None,
            setup: None,
            update: None,
            update_phase: UpdatePhase::Available,
        };
        // First run: no house yet, so set it up by itself.
        if model.house == House::Missing {
            model.start_setup(&sender);
        }
        let games_list = model.games.widget();
        let widgets = view_output!();
        add_app_actions(&sender);
        install_app_icon(&root);
        let kind = user_service::install_kind();
        if let Err(error) = snowlauncher_wine::desktop_entry::ensure_desktop_entry(&kind) {
            eprintln!("snow-launcher: could not write the menu entry: {error}");
        }

        // A newer Snow, only as an AppImage and if the user did not turn
        // it off; off the window's thread (it may ask GitHub).
        if let Some(current) = version_for_updates() {
            sender.spawn_oneshot_command(move || {
                // Debug builds: `SNOW_UPDATE_TEST_JSON=file` reads a GitHub
                // answer from that file instead of asking GitHub.
                #[cfg(debug_assertions)]
                if let Some(json) = std::env::var_os("SNOW_UPDATE_TEST_JSON")
                    .and_then(|path| std::fs::read_to_string(path).ok())
                {
                    let latest = snowlauncher_core::update::parse_latest_release(&json);
                    return CommandOutput::UpdateFound(snowlauncher_core::update::update_to(
                        &current, latest,
                    ));
                }
                CommandOutput::UpdateFound(snowlauncher_wine::update_check::available_update(
                    &current,
                ))
            });
        }

        // With "Start Snow at login" off, or after "Quit Snow Launcher",
        // opening the window is what starts Snow again.
        sender.spawn_oneshot_command(|| {
            // An AppImage sets its service up by itself (first run, or
            // after the AppImage moved).
            let setup = user_service::ensure_service(&user_service::install_kind())
                .map_err(|error| error.to_string());
            let started =
                if user_service::is_installed() && !user_service::is_active().unwrap_or(true) {
                    user_service::start().map_err(|error| error.to_string())
                } else {
                    Ok(())
                };
            CommandOutput::SnowdStarted(setup.and_then(|setup| started.map(|()| setup)))
        });
        // The real scale is known once the window is on a monitor.
        let scale_sender = sender.input_sender().clone();
        root.connect_scale_factor_notify(move |window| {
            scale_sender.emit(Msg::Scale(window.scale_factor()));
        });
        let placeholder = gtk::Label::builder()
            .label("No games in the library yet")
            .margin_top(12)
            .margin_bottom(12)
            .css_classes(["dim-label"])
            .build();
        widgets.games_list.set_placeholder(Some(&placeholder));

        #[cfg(debug_assertions)]
        screenshot_for_development(&root);

        // `adw::Clamp` measures in "sp" (follows the text size), converted
        // with GTK's text DPI. Without a settings service (minimal window
        // managers, containers) that DPI is unset (-1), the conversion
        // breaks and the whole column collapses to a word's width (E7,
        // O10). Then use plain pixels.
        if gtk::Settings::default().is_none_or(|settings| settings.gtk_xft_dpi() <= 0) {
            widgets.clamp.set_unit(adw::LengthUnit::Px);
        }

        // Refresh in the background until the window closes.
        sender.command(|out, shutdown| {
            shutdown
                .register(async move {
                    let mut tracker = SessionTracker::default();
                    let mut games_read: Option<Instant> = None;
                    let mut was_ready = false;
                    loop {
                        let rows = status_rows(&query_async().await, &service_hint());
                        let house = read_house();
                        let battlenet = battlenet_view(&house, &mut tracker);
                        let is_ready = battlenet == BattlenetView::Ready;
                        // Launch codes show up in the log at login: reread
                        // the games then, besides every 30 s.
                        let games_due = games_read.is_none_or(|at| at.elapsed() >= GAMES_EVERY)
                            || (is_ready && !was_ready);
                        was_ready = is_ready;
                        let cards = if games_due {
                            games_read = Some(Instant::now());
                            // The first icon extraction reads the game's
                            // executable: keep it off this thread.
                            let for_games = house.clone();
                            let read = tokio::task::spawn_blocking(move || read_games(&for_games));
                            Some(read.await.unwrap_or_default())
                        } else {
                            None
                        };
                        let starting = matches!(
                            battlenet,
                            BattlenetView::Starting | BattlenetView::LoggingIn
                        );
                        let message = CommandOutput::Refreshed {
                            rows,
                            house,
                            battlenet,
                            cards,
                        };
                        if out.send(message).is_err() {
                            break;
                        }
                        let pause = if starting {
                            REFRESH_WHILE_STARTING
                        } else {
                            REFRESH_EVERY
                        };
                        tokio::time::sleep(pause).await;
                    }
                })
                .drop_on_shutdown()
        });

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Msg, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            Msg::Preferences => preferences::dialog().present(Some(root)),
            Msg::About => about_dialog().present(Some(root)),
            Msg::UpdateButton => match self.update_phase {
                UpdatePhase::Available => self.install_update(&sender),
                UpdatePhase::Downloading => {}
                UpdatePhase::Installed => restart_into_update(),
            },
            Msg::QuitSnow => {
                sender.spawn_oneshot_command(|| {
                    let result = match user_service::is_active() {
                        Ok(true) => user_service::stop().map_err(|error| error.to_string()),
                        _ => Ok(()),
                    };
                    CommandOutput::SnowStopped(result)
                });
            }
            Msg::InstallBattlenet => self.install(&sender),
            Msg::RetrySetup => self.start_setup(&sender),
            Msg::ImportGame => {
                if let House::Ready { library, .. } = &self.house {
                    let refresh = sender.input_sender().clone();
                    import_dialog::dialog(library, move || refresh.emit(Msg::RefreshGames))
                        .present(Some(root));
                }
            }
            Msg::RefreshGames => {
                let house = self.house.clone();
                sender.spawn_oneshot_command(move || CommandOutput::Games(read_games(&house)));
            }
            Msg::OpenDownloadPage => {
                // The browser downloads it, not Snow.
                let opened = gtk::gio::AppInfo::launch_default_for_uri(
                    OFFICIAL_DOWNLOAD_PAGE,
                    gtk::gio::AppLaunchContext::NONE,
                );
                if let Err(error) = opened {
                    eprintln!("snow-launcher: could not open {OFFICIAL_DOWNLOAD_PAGE}: {error}");
                }
            }
            Msg::OpenBattlenet => self.act(Job::OpenBattlenet, &sender),
            Msg::Scale(scale) => {
                if scale != self.art.scale {
                    self.art = Illustrations::render(scale);
                }
            }
            Msg::Play(card) => {
                if let Some(code) = card.launch_code {
                    let job = Job::Play {
                        name: card.name,
                        code,
                    };
                    self.act(job, &sender);
                }
            }
        }
    }

    fn update_cmd_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        message: CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        match message {
            CommandOutput::Refreshed {
                rows,
                house,
                battlenet,
                cards,
            } => {
                self.rows = rows;
                self.house = house;
                self.battlenet = battlenet;
                if let Some(cards) = cards {
                    self.set_cards(cards);
                }
            }
            CommandOutput::Installing(state, elapsed) => {
                self.install = Some((state, elapsed));
                if !matches!(state, InstallState::Installing { .. }) {
                    self.busy = false;
                    if state == InstallState::Done {
                        self.install = None;
                        self.house = read_house();
                    }
                }
            }
            CommandOutput::Games(cards) => self.set_cards(cards),
            CommandOutput::SetupStep(step, number, total) => {
                self.setup = Some(SetupState::Creating {
                    step,
                    number,
                    total,
                });
            }
            CommandOutput::SetupMissing(missing) => self.setup = Some(SetupState::Missing(missing)),
            CommandOutput::SetupFailed(problem) => self.setup = Some(SetupState::Failed(problem)),
            CommandOutput::SetupDone(other_proton) => {
                self.setup = None;
                self.house = read_house();
                let title = match other_proton {
                    None => "Snow's house is ready. Next: install Battle.net.".to_owned(),
                    // Short: a toast shows one line.
                    Some(proton) => format!("House ready with {proton}. GE-Proton is recommended."),
                };
                let toast = adw::Toast::builder()
                    .title(title)
                    .timeout(10)
                    .use_markup(false)
                    .build();
                widgets.toasts.add_toast(toast);
            }
            CommandOutput::UpdateFound(release) => self.update = release,
            CommandOutput::UpdateInstalled(Ok(())) => self.update_phase = UpdatePhase::Installed,
            CommandOutput::UpdateInstalled(Err(problem)) => {
                self.update_phase = UpdatePhase::Available;
                let toast = adw::Toast::builder()
                    .title(format!("Snow Launcher was not updated: {problem}"))
                    .use_markup(false)
                    .timeout(0)
                    .build();
                widgets.toasts.add_toast(toast);
            }
            CommandOutput::SnowdStarted(Err(problem)) => {
                eprintln!("snow-launcher: could not start snowd: {problem}");
            }
            CommandOutput::SnowdStarted(Ok(update)) => {
                let text = match update {
                    // First run, as an AppImage (written) or a package
                    // (turned on): the same news for the user.
                    user_service::ServiceUpdate::Installed
                    | user_service::ServiceUpdate::Enabled => Some(
                        "Snow now runs in the background: the tray icon and the protections while \
                         you play start with your session (Preferences → Start Snow at login).",
                    ),
                    user_service::ServiceUpdate::Repointed => {
                        Some("Snow's background service now runs this AppImage from its new place.")
                    }
                    user_service::ServiceUpdate::Unchanged => None,
                };
                if let Some(text) = text {
                    let toast = adw::Toast::builder()
                        .title(text)
                        .use_markup(false)
                        .timeout(10)
                        .build();
                    widgets.toasts.add_toast(toast);
                }
            }
            CommandOutput::SnowStopped(Ok(())) => relm4::main_application().quit(),
            CommandOutput::SnowStopped(Err(problem)) => {
                let toast = adw::Toast::builder()
                    .title(format!(
                        "Could not stop Snow's background service: {problem}"
                    ))
                    .use_markup(false)
                    .build();
                widgets.toasts.add_toast(toast);
            }
            CommandOutput::InstallFailed(text) => {
                self.busy = false;
                self.install = None;
                let toast = adw::Toast::builder()
                    .title(text)
                    .use_markup(false)
                    .timeout(10)
                    .build();
                widgets.toasts.add_toast(toast);
            }
            CommandOutput::ActionDone(text) => {
                self.busy = false;
                let toast = adw::Toast::builder().title(text).use_markup(false).build();
                widgets.toasts.add_toast(toast);
            }
        }
        self.update_view(widgets, sender);
    }
}

/// Whether Battle.net runs in the house and how far it got, from its
/// processes and its session log.
fn battlenet_view(house: &House, tracker: &mut SessionTracker) -> BattlenetView {
    let House::Ready { prefix, .. } = house else {
        return BattlenetView::Closed;
    };
    // Processes are matched by their canonical WINEPREFIX.
    let prefix = std::fs::canonicalize(prefix).unwrap_or_else(|_| prefix.clone());
    let running = battlenet_pid(&prefix).ok().flatten().is_some();
    tracker.update(
        running,
        newest_session_log(&prefix),
        Instant::now(),
        |log| session_stage(log).ok(),
    )
}

/// The library's games, with launch codes from Battle.net's logs.
fn read_games(house: &House) -> Vec<GameCard> {
    match house {
        House::Ready { prefix, library } => {
            let games = installed_games(library, &known_product_codes(prefix));
            game_cards(&games, game_icon)
        }
        _ => Vec::new(),
    }
}

/// Illustration height in the window, in logical pixels.
const ILLUSTRATION_HEIGHT: i32 = 200;

/// The illustrations, rasterized for one scale factor.
struct Illustrations {
    scale: i32,
    empty: Option<gtk::gdk::Texture>,
    error: Option<gtk::gdk::Texture>,
    /// The doghouse with 0 to 3 lights on.
    lights: Vec<Option<gtk::gdk::Texture>>,
}

impl Illustrations {
    fn render(scale: i32) -> Self {
        let scale = scale.max(1);
        Self {
            scale,
            empty: texture("empty.svg", EMPTY_SVG, scale),
            error: texture("error.svg", ERROR_SVG, scale),
            lights: LIGHTS_SVG
                .iter()
                .enumerate()
                .map(|(on, bytes)| texture(&format!("progress-{on}.svg"), bytes, scale))
                .collect(),
        }
    }
}

/// Rasterizes an embedded SVG at the height it is shown, in device pixels
/// (`ILLUSTRATION_HEIGHT` × `scale`). Loading the SVG at its own small
/// size (128 px) and stretching it was what made it blurry.
fn texture(name: &str, bytes: &'static [u8], scale: i32) -> Option<gtk::gdk::Texture> {
    images::svg_texture(name, bytes, ILLUSTRATION_HEIGHT * scale)
}

/// Development aid, only in debug builds: with `SNOW_SCREENSHOT=file.png`,
/// the window draws itself into that PNG after 6 seconds (and every 6 s,
/// up to a minute), so its look can be checked without a screen grab.
#[cfg(debug_assertions)]
fn screenshot_for_development(window: &adw::ApplicationWindow) {
    let Some(path) = std::env::var_os("SNOW_SCREENSHOT") else {
        return;
    };
    // `SNOW_SCREENSHOT_SHOW=about|preferences` opens that dialog first.
    if let Ok(which) = std::env::var("SNOW_SCREENSHOT_SHOW") {
        let parent = window.clone();
        gtk::glib::timeout_add_seconds_local_once(2, move || match which.as_str() {
            "about" => about_dialog().present(Some(&parent)),
            "preferences" => preferences::dialog().present(Some(&parent)),
            _ => {}
        });
    }
    let window = window.clone();
    let mut shots = 0;
    gtk::glib::timeout_add_seconds_local(6, move || {
        shots += 1;
        let paintable = gtk::WidgetPaintable::new(Some(&window));
        let (width, height) = (window.width(), window.height());
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let saved = snapshot
            .to_node()
            .zip(window.native())
            .and_then(|(node, native)| {
                let texture = native.renderer()?.render_texture(&node, None);
                texture.save_to_png(&path).ok()
            });
        if saved.is_none() {
            eprintln!("snow-launcher: could not save the screenshot");
        }
        if shots < 10 {
            gtk::glib::ControlFlow::Continue
        } else {
            gtk::glib::ControlFlow::Break
        }
    });
}

const APP_ICON_SVG: &[u8] =
    include_bytes!("../../../data/icons/io.github.ninjairocode.SnowLauncher.svg");

/// Makes Snow's icon findable by name (the window, the About dialog):
/// until a package installs it in the icon theme, the embedded SVG is
/// written to a folder of our own under `$XDG_RUNTIME_DIR`, added to the
/// theme's search path. A failure only means no icon.
fn install_app_icon(window: &adw::ApplicationWindow) {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(runtime).join("snow-launcher/gui-icons");
    let file = dir.join(format!("{APP_ID}.svg"));
    let about = dir.join(format!("{ABOUT_ICON}.svg"));
    let written = std::fs::create_dir_all(&dir)
        .and_then(|()| snowlauncher_wine::house::write_atomic(&file, APP_ICON_SVG))
        .and_then(|()| snowlauncher_wine::house::write_atomic(&about, ABOUT_SVG));
    if written.is_err() {
        return;
    }
    gtk::IconTheme::for_display(&gtk::prelude::WidgetExt::display(window)).add_search_path(&dir);
    gtk::Window::set_default_icon_name(APP_ID);
}

/// The name `about.svg` gets among the window's icons (see
/// `install_app_icon`): "About" shows it in place of the app icon.
const ABOUT_ICON: &str = "io.github.ninjairocode.SnowLauncher-about";

/// How to get the background service going, for this install (shown when
/// it is not running).
fn service_hint() -> String {
    use snowlauncher_wine::user_service;
    if user_service::is_installed() {
        "Close Snow Launcher and open it again to start it.".to_owned()
    } else {
        user_service::install_kind().service_setup_hint().to_owned()
    }
}

/// "About Snow Launcher".
fn about_dialog() -> adw::AboutDialog {
    let about = adw::AboutDialog::builder()
        .application_name("Snow Launcher")
        .application_icon(ABOUT_ICON)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("ninjairocode")
        .comments(
            "Keeps the official Battle.net app well configured and watched over on Linux.\n\n\
             An independent project, not affiliated with, endorsed or sponsored by \
             Blizzard Entertainment.",
        )
        .website("https://github.com/ninjairocode/snow-launcher")
        .issue_url("https://github.com/ninjairocode/snow-launcher/issues")
        .license_type(gtk::License::Gpl30)
        .developers(["ninjairocode"])
        .artists(["ninjairocode (Snow, the boxer in the wizard hat)"])
        .build();
    // GPL 3.0 above means "version 3 or later", as in Cargo.toml.
    about.add_acknowledgement_section(Some("Developed with the help of"), &["Claude (Anthropic)"]);
    // umu-launcher's umu-run (GPL-3.0) is built in (third_party/umu-launcher).
    about.add_legal_section(
        "umu-launcher",
        Some("© Open Wine Components contributors\nhttps://github.com/Open-Wine-Components/umu-launcher"),
        gtk::License::Gpl30Only,
        None,
    );
    about
}

/// The version to compare with GitHub's latest release, or `None` when
/// Snow does not look: not an AppImage (a package is updated by the
/// system), or `[updates] check` is off. Debug builds can pretend with
/// `SNOW_UPDATE_TEST_CURRENT=0.0.9`, to see the banner.
fn version_for_updates() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(pretend) = std::env::var("SNOW_UPDATE_TEST_CURRENT") {
        return Some(pretend);
    }
    let checks = snowlauncher_wine::config_file::default_config_path()
        .and_then(|path| {
            snowlauncher_wine::config_file::read_config(&path)
                .ok()
                .flatten()
        })
        .is_none_or(|loaded| loaded.config.updates.check);
    (user_service::install_kind().offers_updates() && checks)
        .then(|| snowlauncher_wine::update_check::CURRENT_VERSION.to_owned())
}

/// Where the update banner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdatePhase {
    Available,
    Downloading,
    Installed,
}

/// The AppImage file this window runs from, if any.
fn running_appimage() -> Option<std::path::PathBuf> {
    match user_service::install_kind() {
        snowlauncher_core::packaging::InstallKind::AppImage(image) => Some(image),
        _ => None,
    }
}

/// Set when the window closes to restart into a new version: `main`
/// starts it once GTK is done (one instance per app id, so not before).
static RESTART_INTO: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Restarts Snow into the version just installed: `snowd` through its
/// service, then this window (closed now, opened again by `main`).
fn restart_into_update() {
    if user_service::is_active().unwrap_or(false) {
        if let Err(error) = user_service::restart() {
            eprintln!("snow-launcher: could not restart snowd: {error}");
        }
    }
    if let Some(appimage) = running_appimage() {
        let _ = RESTART_INTO.set(appimage);
    }
    relm4::main_application().quit();
}

/// The header's menu.
fn main_menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();
    menu.append(Some("Preferences"), Some("app.preferences"));
    menu.append(Some("About Snow Launcher"), Some("app.about"));
    let quit = gtk::gio::Menu::new();
    quit.append(Some("Quit Snow Launcher"), Some("app.quit-snow"));
    menu.append_section(None, &quit);
    menu
}

/// The menu's actions, as messages to the window.
fn add_app_actions(sender: &ComponentSender<App>) {
    add_app_action(sender, "preferences", || Msg::Preferences);
    add_app_action(sender, "about", || Msg::About);
    add_app_action(sender, "quit-snow", || Msg::QuitSnow);
}

fn add_app_action(sender: &ComponentSender<App>, name: &str, message: fn() -> Msg) {
    let action = gtk::gio::SimpleAction::new(name, None);
    let input = sender.input_sender().clone();
    action.connect_activate(move |_, _| input.emit(message()));
    relm4::main_application().add_action(&action);
}

fn main() {
    let relm = RelmApp::new(APP_ID);
    // `snowd` activates this when the user quits Snow from the tray, so
    // the window closes too.
    let app = relm4::main_application();
    let quit = gtk::gio::SimpleAction::new("quit", None);
    let weak = app.downgrade();
    quit.connect_activate(move |_, _| {
        if let Some(app) = weak.upgrade() {
            app.quit();
        }
    });
    app.add_action(&quit);
    relm.run::<App>(());

    // After "Restart" on the update banner: GTK has let go of the app id,
    // so the new AppImage can start as the one instance.
    if let Some(appimage) = RESTART_INTO.get() {
        use std::os::unix::process::CommandExt;
        if let Err(error) = std::process::Command::new(appimage)
            .process_group(0)
            .spawn()
        {
            eprintln!(
                "snow-launcher: could not start {}: {error}",
                appimage.display()
            );
        }
    }
}

"""Every GSettings key the tool offers.

A key is listed only if the code of Lomiri, its keyboard or its indicators reads it: Lomiri's
schemas also declare plenty of keys that nothing uses, and those would be switches that do nothing.
No Qt in here.
"""

SHELL = "com.lomiri.Shell"
LAUNCHER = "com.lomiri.Shell.Launcher"
KEYBOARD = "com.lomiri.keyboard.maliit"
CLOCK = "org.ayatana.indicator.datetime"
SESSION_MENU = "org.ayatana.indicator.session"
QTMIR = "com.canonical.qtmir"


def section(title):
    return {"kind": "section", "title": title}


def _row(kind, schema, key, title, description="", **extra):
    return dict(kind=kind, schema=schema, key=key, title=title, description=description, **extra)


def switch(schema, key, title, description="", **extra):
    return _row("bool", schema, key, title, description, **extra)


def slider(schema, key, title, minimum, maximum, description="", step=1, unit="", **extra):
    return _row("number", schema, key, title, description,
                minimum=minimum, maximum=maximum, step=step, unit=unit, **extra)


def choice(schema, key, title, choices, description="", **extra):
    """`choices` is a list of (value, label)."""
    return _row("choice", schema, key, title, description,
                values=[value for value, _ in choices], labels=[label for _, label in choices], **extra)


def text(schema, key, title, description="", **extra):
    return _row("text", schema, key, title, description, **extra)


def words(schema, key, title, description="", **extra):
    return _row("list", schema, key, title, description, **extra)


KEYBOARD_THEMES = ["Ambiance", "SuruDark", "SuruBlack", "JustBlack", "JustGrey", "JustWhite",
                   "BorderedBlack", "BorderedGrey", "BorderedWhite"]

PAGES = [
    {"id": "appearance", "title": "Appearance", "subtitle": "Wallpaper, light mode and effects", "rows": [
        section("Theme"),
        switch(SHELL, "light-mode", "Light mode", "Light panel and menus."),
        switch(SHELL, "enable-blur", "Blur effects",
               "Turn this off for a faster interface, especially without GPU acceleration."),
        section("Wallpaper"),
        choice(SHELL, "background-picture-uri", "Installed wallpapers", [], source="wallpapers"),
        text(SHELL, "background-picture-uri", "Wallpaper address",
             "For your own picture: file:///path/to/picture.jpg"),
        section("Launcher button"),
        text(LAUNCHER, "logo-picture-uri", "Logo", "A picture address. Empty uses the default."),
        text(LAUNCHER, "home-button-background-color", "Background colour",
             "Like #3DDC84. Empty uses orange."),
    ]},
    {"id": "windows", "title": "Windows and apps", "subtitle": "Usage mode, workspaces and multitasking", "rows": [
        choice(SHELL, "usage-mode", "Usage mode",
               [("Staged", "Staged (phone)"), ("Windowed", "Windowed (desktop)"), ("Automatic", "Automatic")],
               "Lomiri falls back to Staged on small screens, and switches when a mouse is plugged in or out."),
        section("Windowed mode"),
        switch(SHELL, "enable-workspace", "Workspaces", "Several desktops in the app spread."),
        switch(SHELL, "force-enable-workspace", "Workspaces in every mode",
               "Experimental: also outside windowed mode."),
        section("Staged mode"),
        slider(SHELL, "side-stage-width", "Side stage width", 0.75, 2.25,
               "Width of the second app on tablets.", step=0.05, unit="×"),
        words(QTMIR, "lifecycle-exempt-appids", "Never suspend these apps",
              "App IDs separated by commas. Lomiri pauses apps in the background unless listed here."),
        section("Screenshots"),
        switch(SHELL, "enable-screenshot-editor", "Edit screenshots after taking them"),
    ]},
    {"id": "launcher", "title": "Launcher", "subtitle": "Autohide and width", "rows": [
        switch(SHELL, "autohide-launcher", "Autohide",
               "Only matters in windowed mode. In staged mode the launcher always hides."),
        slider(SHELL, "launcher-width", "Width", 6, 12, "In grid units.", unit=" gu"),
    ]},
    {"id": "edges", "title": "Edges and pointer", "subtitle": "Swipe areas and pushing the mouse", "rows": [
        section("Touch"),
        slider(SHELL, "edge-drag-width", "Edge swipe width", 1, 8,
               "How far from the screen edge a swipe can start. Raise it if swipes are hard to catch, "
               "for example with a case on.", unit=" gu"),
        section("Mouse"),
        slider(SHELL, "edge-barrier-sensitivity", "Sensitivity", 1, 100,
               "How easily pushing against an edge reveals the launcher or app spread."),
        slider(SHELL, "edge-barrier-min-push", "Minimum push", 1, 50),
        slider(SHELL, "edge-barrier-max-push", "Maximum push", 20, 500, step=10),
    ]},
    {"id": "keyboard", "title": "On-screen keyboard", "subtitle": "Typing, feedback and looks", "rows": [
        section("Showing it"),
        switch(SHELL, "always-show-osk", "Always show",
               "Lomiri thinks a physical keyboard is always attached here. Leave this on unless you use one.",
               reset_to="true"),
        switch(SHELL, "osk-switch-visible", "Keyboard switch on password screens"),
        switch(KEYBOARD, "stay-hidden", "Never show"),
        section("Typing"),
        switch(KEYBOARD, "auto-capitalization", "Auto-capitalization"),
        switch(KEYBOARD, "predictive-text", "Word suggestions"),
        switch(KEYBOARD, "auto-completion", "Auto-correction"),
        switch(KEYBOARD, "spell-checking", "Spell checking"),
        switch(KEYBOARD, "double-space-full-stop", "Double space types a full stop"),
        section("Feedback and looks"),
        switch(KEYBOARD, "enable-magnifier", "Enlarge the pressed key"),
        switch(KEYBOARD, "key-press-feedback", "Key press sound"),
        choice(KEYBOARD, "theme", "Theme", [(name, name) for name in KEYBOARD_THEMES]),
        slider(KEYBOARD, "opacity", "Opacity", 0.5, 1.0, step=0.05),
        switch(KEYBOARD, "disable-height", "Float over apps",
               "Apps are not resized to make room for the keyboard."),
    ]},
    {"id": "panel", "title": "Panel menus", "subtitle": "The pull-down indicator menus", "rows": [
        switch(SHELL, "enable-indicator-menu", "Pull-down menus"),
        slider(SHELL, "indicator-menu-width", "Menu width", 0.75, 2.25,
               "Width of indicator and app menus on large screens.", step=0.05, unit="×"),
    ]},
    {"id": "clock", "title": "Clock and calendar", "subtitle": "The panel clock", "rows": [
        choice(CLOCK, "time-format", "Time format",
               [("locale-default", "Follow the language"), ("12-hour", "12-hour"),
                ("24-hour", "24-hour"), ("custom", "Custom")]),
        text(CLOCK, "custom-time-format", "Custom format",
             "Used when the format is Custom. strftime codes, e.g. %a %H:%M"),
        switch(CLOCK, "show-seconds", "Seconds"),
        switch(CLOCK, "show-day", "Day of the week"),
        switch(CLOCK, "show-date", "Date"),
        switch(CLOCK, "show-year", "Year"),
        section("In the menu"),
        switch(CLOCK, "show-calendar", "Calendar"),
        switch(CLOCK, "show-week-numbers", "Week numbers"),
    ]},
    {"id": "session-menu", "title": "Session menu", "subtitle": "Entries in the power menu", "rows": [
        switch(SESSION_MENU, "show-real-name-on-panel", "Show your name on the panel"),
        switch(SESSION_MENU, "suppress-logout-menuitem", "Hide Log Out"),
        switch(SESSION_MENU, "suppress-restart-menuitem", "Hide Restart"),
        switch(SESSION_MENU, "suppress-shutdown-menuitem", "Hide Shut Down"),
        switch(SESSION_MENU, "suppress-logout-restart-shutdown", "Skip the confirmation dialog"),
    ]},
]

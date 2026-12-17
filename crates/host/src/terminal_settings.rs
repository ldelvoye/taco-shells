//! Terminal settings sent to the runtime at startup and on config changes.

use taco_agents::HARNESSES;
use taco_protocol::{CursorShape, RuntimeCommand};
use taco_settings::{Config, CursorStyle, palette_for};

use crate::runtime_client::RuntimeClient;

/// Queues settings for the runtime, including live changes to program status reporting.
pub fn send_terminal_settings(runtime: &RuntimeClient, config: &Config) {
    let commands = terminal_settings_of(config);
    for command in commands {
        runtime.send(command);
    }
}

fn terminal_settings_of(config: &Config) -> Vec<RuntimeCommand> {
    let settings = &config.settings;
    let palette = palette_for(config.appearance);
    let shape = match settings.cursor_style {
        CursorStyle::Block => CursorShape::Block,
        CursorStyle::Bar => CursorShape::Bar,
        CursorStyle::Underline => CursorShape::Underline,
    };
    let scrollback = RuntimeCommand::Scrollback {
        lines: settings.scrollback,
    };
    let colors = RuntimeCommand::Colors(palette.terminal);
    let cursor = RuntimeCommand::CursorDefaults {
        shape,
        blink: settings.cursor_blink,
    };
    let status = RuntimeCommand::ProgramStatusEnabled(settings.agent_activity);
    let mut commands = vec![scrollback, colors, cursor, status];
    for harness in HARNESSES {
        let Some(variable) = harness.plugin_variable() else {
            continue;
        };
        commands.push(RuntimeCommand::ListEntry {
            variable: variable.to_string(),
            on: settings.agent_activity,
        });
    }
    commands
}

#[cfg(test)]
mod tests {
    use taco_agents::CLAUDE;
    use taco_protocol::{CursorShape, RuntimeCommand};
    use taco_settings::{Appearance, ConfigTexts, CursorStyle, palette_for, resolve_config};

    use super::terminal_settings_of;

    #[test]
    fn each_cursor_style_is_its_shape_and_each_setting_comes_from_its_own_field_in_order() {
        let no_files = ConfigTexts {
            settings: None,
            keybindings: None,
        };
        let styles = [
            (CursorStyle::Block, CursorShape::Block),
            (CursorStyle::Bar, CursorShape::Bar),
            (CursorStyle::Underline, CursorShape::Underline),
        ];
        let mut config = resolve_config(&no_files, true);
        let palette = palette_for(Appearance::Dark);
        for (style, shape) in styles {
            config.settings.cursor_style = style;
            // Unlike the defaults, and the two switches unlike each other, so a setting sent from the wrong field shows.
            config.settings.scrollback = 4321;
            config.settings.cursor_blink = false;
            config.settings.agent_activity = true;
            let commands = terminal_settings_of(&config);
            let claude_variable = CLAUDE.plugin_variable().unwrap();
            let expected = vec![
                RuntimeCommand::Scrollback { lines: 4321 },
                RuntimeCommand::Colors(palette.terminal.clone()),
                RuntimeCommand::CursorDefaults {
                    shape,
                    blink: false,
                },
                RuntimeCommand::ProgramStatusEnabled(true),
                RuntimeCommand::ListEntry {
                    variable: claude_variable.to_string(),
                    on: true,
                },
            ];
            assert_eq!(commands, expected, "{style:?}");
        }
        config.settings.agent_activity = false;
        let disabled = terminal_settings_of(&config);
        assert!(disabled.contains(&RuntimeCommand::ProgramStatusEnabled(false)));
    }
}

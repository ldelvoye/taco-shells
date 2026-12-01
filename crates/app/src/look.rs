use gpui::{BoxShadow, Hsla, Rgba, black, px, rgb};
use taco_protocol::Rgb;
use taco_settings::{Appearance, palette_for};

pub const FONT_FAMILY: &str = "Figtree";
pub const TEXT_SIZE: f32 = 12.5;
pub const SMALL_TEXT_SIZE: f32 = 11.5;
pub const TITLE_BAR_HEIGHT: f32 = 38.;
pub const STRIP_WIDTH: f32 = 36.;
pub const STRIP_BUTTON_SIZE: f32 = 28.;
pub const ICON_SIZE: f32 = 16.;
pub const PANEL_TITLE_HEIGHT: f32 = 30.;
pub const ROW_HEIGHT: f32 = 30.;
pub const ROW_RADIUS: f32 = 8.;
pub const TRAY_RADIUS: f32 = 11.;
pub const MARK_SIZE: f32 = 9.;
// Each author's label colour in the agent log, light then dark, all at least 4.5:1 on the panel ground.
const AGENT_INK: [u32; 2] = [0xA8570A, 0xF0A04A];
const USER_INK: [u32; 2] = [0x4F7A1F, 0x7FB239];
const OTHER_AGENT_INK: [u32; 2] = [0x8E4A9E, 0xC08AD6];
// Working and done dark enough for small text, light then dark; needs is already.
const WORKING_TEXT: [u32; 2] = [0xA8570A, 0xF0A04A];
const DONE_TEXT: [u32; 2] = [0x4F7A1F, 0x7FB239];
const TINT_ALPHA: [f32; 2] = [0.14, 0.2];
const GROUP_INK_ANSI: [usize; 6] = [4, 5, 6, 3, 2, 1];

const VEIL_ALPHA: f32 = 0.05;
const STRONG_VEIL_ALPHA: f32 = 0.09;

/// The window's colors for one appearance: the roles `settings` gives, and tints made from them.
#[derive(Clone, Debug)]
pub struct Look {
    pub appearance: Appearance,
    pub panels: Hsla,
    pub terminal_background: Hsla,
    pub text: Hsla,
    pub secondary_text: Hsla,
    pub hairline: Hsla,
    pub selected_card: Hsla,
    pub working: Hsla,
    pub done: Hsla,
    pub needs: Hsla,
    /// A wash of the text color: a tray, a hovered row.
    pub veil: Hsla,
    /// A stronger wash: a pressed or open strip button.
    pub strong_veil: Hsla,
    /// The agent log's label colours for the agent, the user and another agent; the app's is `secondary_text`.
    pub agent_ink: Hsla,
    pub user_ink: Hsla,
    pub other_agent_ink: Hsla,
    pub working_text: Hsla,
    pub done_text: Hsla,
    group_inks: [Hsla; 6],
    tint_alpha: f32,
}

impl Look {
    pub fn new(appearance: Appearance) -> Self {
        let palette = palette_for(appearance);
        let colors = palette.window;
        let text = hsla(colors.text);
        let group_inks = GROUP_INK_ANSI.map(|index| hsla(palette.terminal.ansi[index]));
        let ink_index = match appearance {
            Appearance::Light => 0,
            Appearance::Dark => 1,
        };
        Self {
            appearance,
            panels: hsla(colors.panels),
            terminal_background: hsla(colors.terminal_background),
            text,
            secondary_text: hsla(colors.secondary_text),
            hairline: hsla(colors.hairline),
            selected_card: hsla(colors.selected_card),
            working: hsla(colors.working),
            done: hsla(colors.done),
            needs: hsla(colors.needs),
            veil: text.opacity(VEIL_ALPHA),
            strong_veil: text.opacity(STRONG_VEIL_ALPHA),
            agent_ink: rgb(AGENT_INK[ink_index]).into(),
            user_ink: rgb(USER_INK[ink_index]).into(),
            other_agent_ink: rgb(OTHER_AGENT_INK[ink_index]).into(),
            working_text: rgb(WORKING_TEXT[ink_index]).into(),
            done_text: rgb(DONE_TEXT[ink_index]).into(),
            group_inks,
            tint_alpha: TINT_ALPHA[ink_index],
        }
    }

    /// A tab group's colour on the map, by its place among the tab groups.
    pub fn group_ink(&self, place: usize) -> Hsla {
        self.group_inks[place % self.group_inks.len()]
    }

    /// A light wash of a color, behind text in that color.
    pub fn tint(&self, color: Hsla) -> Hsla {
        color.opacity(self.tint_alpha)
    }

    /// The lift under the one raised thing: the selected row.
    pub fn card_shadow(&self) -> Vec<BoxShadow> {
        let shade = match self.appearance {
            Appearance::Light => self.text.opacity(0.13),
            Appearance::Dark => black().opacity(0.45),
        };
        let lift = BoxShadow::new(px(0.), px(1.), shade).blur_radius(px(3.));
        vec![lift]
    }

    /// The selected card's edge; in dark it has to stand off a lighter card.
    pub fn card_edge(&self) -> Hsla {
        match self.appearance {
            Appearance::Light => self.hairline,
            Appearance::Dark => self.text.opacity(0.12),
        }
    }
}

fn hsla(color: Rgb) -> Hsla {
    let channels = Rgba {
        r: f32::from(color.r) / 255.,
        g: f32::from(color.g) / 255.,
        b: f32::from(color.b) / 255.,
        a: 1.,
    };
    channels.into()
}

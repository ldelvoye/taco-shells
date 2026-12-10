use std::collections::HashSet;

use gpui::{Context, Div, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, px};
use taco_protocol::OlderBuildCard;

use crate::look::Look;
use crate::parts::{bordered_button, close_button, element_id};
use crate::window::WindowView;

const CARD_WIDTH: f32 = 340.;
const RESTART_TO_UPDATE: &str = "Restart to update";

/// What the services have reported that the window shows as cards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notices {
    pub config_problems: Vec<String>,
    pub problems: Vec<String>,
    /// The version of a downloaded update waiting to be applied.
    pub update: Option<String>,
    pub update_problem: Option<String>,
}

/// What a dismissed card is remembered by, so it comes back only when its news changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Dismissal {
    /// Every config problem, as one text.
    Config(String),
    Problem(String),
    /// The older-build card, as its title and lines joined by newlines.
    OlderBuild(String),
    /// The ready update's version, and why it could not be applied, if it could not.
    Update {
        version: String,
        problem: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerAction {
    RestartToUpdate,
}

/// One card over the middle.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub title: Option<String>,
    pub lines: Vec<String>,
    pub action: Option<BannerAction>,
    /// None for a card that stays until its cause goes, the runtime's death.
    pub dismissal: Option<Dismissal>,
}

/// The cards to show, in a fixed order: the workspace's problem, the older-build card, the config's, the services', then a ready update.
pub fn banners_of(
    notices: &Notices,
    workspace_problem: Option<&str>,
    older_build: Option<&OlderBuildCard>,
    dismissed: &HashSet<Dismissal>,
) -> Vec<Banner> {
    let mut banners = Vec::new();
    if let Some(problem) = workspace_problem {
        banners.push(Banner {
            title: None,
            lines: vec![problem.to_string()],
            action: None,
            dismissal: None,
        });
    }
    if let Some(card) = older_build {
        let mut texts = vec![card.title.clone()];
        texts.extend(card.lines.iter().cloned());
        let signature = texts.join("\n");
        banners.push(Banner {
            title: Some(card.title.clone()),
            lines: card.lines.clone(),
            action: None,
            dismissal: Some(Dismissal::OlderBuild(signature)),
        });
    }
    if !notices.config_problems.is_empty() {
        let signature = notices.config_problems.join("\n");
        banners.push(Banner {
            title: None,
            lines: notices.config_problems.clone(),
            action: None,
            dismissal: Some(Dismissal::Config(signature)),
        });
    }
    for problem in &notices.problems {
        banners.push(Banner {
            title: None,
            lines: vec![problem.clone()],
            action: None,
            dismissal: Some(Dismissal::Problem(problem.clone())),
        });
    }
    if let Some(version) = &notices.update {
        let problem = notices.update_problem.as_deref();
        let update = update_banner(version, problem);
        banners.push(update);
    }
    banners.retain(|banner| match &banner.dismissal {
        Some(dismissal) => !dismissed.contains(dismissal),
        None => true,
    });
    banners
}

fn update_banner(version: &str, problem: Option<&str>) -> Banner {
    let mut lines = vec![format!("Taco Shells {version} is ready.")];
    let mut action = Some(BannerAction::RestartToUpdate);
    // An update that failed to apply says why where its button was.
    if let Some(problem) = problem {
        lines.push(problem.to_string());
        action = None;
    }
    let dismissal = Dismissal::Update {
        version: version.to_string(),
        problem: problem.map(str::to_string),
    };
    Banner {
        title: None,
        lines,
        action,
        dismissal: Some(dismissal),
    }
}

/// The banners as a stack of cards in the middle's top-right corner, `below` pixels down so they never cover a page's header.
pub fn banner_cards(
    banners: &[Banner],
    below: f32,
    look: &Look,
    cx: &mut Context<WindowView>,
) -> Div {
    let mut cards = Vec::new();
    for (index, banner) in banners.iter().enumerate() {
        let card = div()
            .w(px(CARD_WIDTH))
            .py(px(8.))
            .px(px(10.))
            .bg(look.panels)
            .border_1()
            .border_color(look.hairline)
            .rounded(px(8.))
            .shadow(look.card_shadow());
        cards.push(filled(card, index, banner, look, cx));
    }
    div()
        .absolute()
        .top(px(below + 10.))
        .right(px(10.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(cards)
}

fn filled(
    container: Div,
    index: usize,
    banner: &Banner,
    look: &Look,
    cx: &mut Context<WindowView>,
) -> Div {
    let mut rows = Vec::new();
    if let Some(title) = &banner.title {
        let heading = div().font_weight(FontWeight::SEMIBOLD).child(title.clone());
        rows.push(heading);
    }
    for line in &banner.lines {
        rows.push(div().child(line.clone()));
    }
    let text = div().flex().flex_col().flex_1().min_w_0().children(rows);
    let mut line = container.flex().items_center().gap(px(10.)).child(text);
    if let Some(BannerAction::RestartToUpdate) = banner.action {
        let id = element_id("banner-action", index);
        let button = bordered_button(id, RESTART_TO_UPDATE, look)
            .on_click(cx.listener(|view, _, _, _| view.apply_update()));
        line = line.child(button);
    }
    if let Some(dismissal) = &banner.dismissal {
        let dismissed = dismissal.clone();
        let id = element_id("banner-dismiss", index);
        let close = close_button(id, look).on_click(cx.listener(move |view, _, _, cx| {
            view.dismiss_banner(dismissed.clone(), cx);
        }));
        line = line.child(close);
    }
    line
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use taco_protocol::OlderBuildCard;

    use super::{BannerAction, Dismissal, Notices, banners_of};

    #[test]
    fn a_dismissed_card_comes_back_only_when_its_news_changes() {
        let notices = Notices {
            config_problems: vec!["settings.json: line 4".to_string()],
            problems: vec!["Every focus port is taken.".to_string()],
            update: Some("0.27.0".to_string()),
            update_problem: None,
        };
        let dismissed = HashSet::from([
            Dismissal::Config("settings.json: line 4".to_string()),
            Dismissal::Problem("Every focus port is taken.".to_string()),
            Dismissal::Update {
                version: "0.27.0".to_string(),
                problem: None,
            },
        ]);
        let all_gone = banners_of(&notices, Some("The runtime stopped."), None, &dismissed);
        let kept: Vec<_> = all_gone.iter().map(|banner| banner.lines.clone()).collect();
        assert_eq!(kept, [vec!["The runtime stopped.".to_string()]]);

        let card = OlderBuildCard {
            title: "You're running an older Taco Shells".to_string(),
            lines: vec!["First line.".to_string(), "Second line.".to_string()],
        };
        let fresh_all = banners_of(
            &notices,
            Some("The runtime stopped."),
            Some(&card),
            &HashSet::new(),
        );
        let placed: Vec<_> = fresh_all
            .iter()
            .map(|banner| banner.title.clone())
            .collect();
        assert_eq!(placed[0], None);
        assert_eq!(
            placed[1].as_deref(),
            Some("You're running an older Taco Shells")
        );
        assert_eq!(fresh_all[1].lines, ["First line.", "Second line."]);
        assert_eq!(fresh_all[2].lines, ["settings.json: line 4"]);
        let joined = "You're running an older Taco Shells\nFirst line.\nSecond line.".to_string();
        assert_eq!(
            fresh_all[1].dismissal,
            Some(Dismissal::OlderBuild(joined.clone()))
        );
        let card_dismissed = HashSet::from([Dismissal::OlderBuild(joined)]);
        let without = banners_of(&notices, None, Some(&card), &card_dismissed);
        let titles: Vec<_> = without
            .iter()
            .filter_map(|banner| banner.title.clone())
            .collect();
        assert!(titles.is_empty());

        let newer = Notices {
            config_problems: vec!["settings.json: line 9".to_string()],
            update: Some("0.28.0".to_string()),
            update_problem: Some("The update could not be applied.".to_string()),
            ..notices.clone()
        };
        let back = banners_of(&newer, None, None, &dismissed);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].lines, ["settings.json: line 9"]);
        let update = &back[1];
        let expected_lines = [
            "Taco Shells 0.28.0 is ready.",
            "The update could not be applied.",
        ];
        assert_eq!(update.lines, expected_lines);
        assert_eq!(update.action, None);

        let failed = Notices {
            update_problem: Some("The update could not be applied.".to_string()),
            ..notices.clone()
        };
        let reason_shown = banners_of(&failed, None, None, &dismissed);
        let shown_lines: Vec<_> = reason_shown.iter().map(|banner| &banner.lines).collect();
        let ready_and_why = [
            "Taco Shells 0.27.0 is ready.",
            "The update could not be applied.",
        ];
        assert_eq!(shown_lines, [&ready_and_why]);

        let fresh = banners_of(&notices, None, None, &HashSet::new());
        let last = fresh.last().unwrap();
        assert_eq!(last.action, Some(BannerAction::RestartToUpdate));
    }
}

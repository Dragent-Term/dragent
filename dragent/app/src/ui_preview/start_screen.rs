//! The start screen with no project open: a few recent projects, one saved
//! computer, and the card that starts a chat without a project.

use std::path::PathBuf;

use warpui::elements::{Align, ConstrainedBox, Container, Element};
use warpui_core::scene::Border;

use super::Preview;
use crate::settings::machines_store::MachineStatus;
use crate::theme::Theme;
use crate::workspace::ambient_background::AmbientBackground;
use crate::workspace::{project_start_preview, ProjectStartProps, StartMachine};

impl Preview {
    pub(super) fn start_screen_preview(&self, theme: &Theme, narrow: bool) -> Box<dyn Element> {
        let width = if narrow { 420.0 } else { 880.0 };
        let recent = [
            PathBuf::from("/demo/acme-app"),
            PathBuf::from("/demo/design-system"),
        ];
        let machines = [StartMachine {
            id: "build-server".into(),
            name: "Build server".into(),
            endpoint: "dev@build.example.com".into(),
            host: "build.example.com".into(),
            status: MachineStatus::Connected,
        }];
        // The card is drawn whatever the chat setting says: a preview
        // must not change saved settings to show it.
        let screen = project_start_preview(
            ProjectStartProps {
                workspace_view_id: self.view_id,
                theme,
                ui_font: self.ui,
                editor: &self.search,
                mode: None,
                has_input: false,
                busy: false,
                error: None,
                active_project: None,
                recent_projects: &recent,
                recent_ssh_hosts: &[],
                ssh_config_hosts: &[],
                machines: &machines,
                available_width: width,
                mouse_states: &self.hovers,
            },
            true,
        );
        let column = Container::new(AmbientBackground::new(screen, theme).finish())
            .with_background_color(theme.content_background())
            .with_border(Border::all(1.0).with_border_color(theme.border()))
            .finish();
        Align::new(
            ConstrainedBox::new(column)
                .with_width(width)
                .with_height(820.0)
                .finish(),
        )
        .finish()
    }
}

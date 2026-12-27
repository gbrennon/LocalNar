use std::sync::Arc;

use localnar_domain::ModelInfo;
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    widgets::TableState,
};

use crate::tui::widgets::{
    model_row::ModelRow,
    themes::{GBadwolf, Theme},
};

/// Table of the models a search found, one row per model.
#[derive(Clone)]
pub struct ModelTableWidget {
    models: Vec<ModelInfo>,
    state: TableState,
    theme: Arc<dyn Theme>,
}

impl ModelTableWidget {
    const TITLE: &'static str = "Models";
    const HIGHLIGHT_SYMBOL: &'static str = "> ";
    const NAME_MIN_WIDTH: u16 = 24;
    const QUANTIZATION_WIDTH: u16 = 8;
    const SIZE_WIDTH: u16 = 9;
    const PARAMETERS_WIDTH: u16 = 8;
    const CONTEXT_WIDTH: u16 = 8;
    const CAPABILITIES_WIDTH: u16 = 12;
    const COLUMN_SPACING: u16 = 1;

    /// Builds an empty table with default theme.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds an empty table with an injected theme.
    pub fn with_theme(theme: Arc<dyn Theme>) -> Self {
        Self {
            models: Vec::new(),
            state: TableState::default(),
            theme,
        }
    }
    /// Replaces the described models, selecting the first of them.
    pub fn show(&mut self, models: Vec<ModelInfo>) {
        self.models = models;
        self.state.select(self.first_selectable());
    }

    /// Drops every row, leaving nothing selected.
    pub fn clear(&mut self) {
        self.models.clear();
        self.state.select(None);
    }

    /// Moves the selection one row down, wrapping past the last row.
    pub fn next(&mut self) {
        self.select_relative(true);
    }

    /// Moves the selection one row up, wrapping past the first row.
    pub fn previous(&mut self) {
        self.select_relative(false);
    }

    /// The model the selected row stands for.
    pub fn selected_model(&self) -> Option<&ModelInfo> {
        self.state
            .selected()
            .and_then(|selected| self.models.get(selected))
            .filter(|model| model.availability().is_available())
    }

    /// The number of rows the table holds.
    pub fn row_count(&self) -> usize {
        self.models.len()
    }

    /// Renders the table into `area`.
    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        if self.models.is_empty() {
            // Show a centered message when no models are available
            let text = ratatui::widgets::Paragraph::new("Fetching models...")
                .style(self.theme.content())
                .alignment(ratatui::layout::Alignment::Center)
                .block(
                    ratatui::widgets::Block::default()
                        .borders(ratatui::widgets::Borders::ALL)
                        .title(Self::TITLE)
                        .title_style(self.theme.title())
                        .border_style(self.theme.border())
                        .style(self.theme.content()),
                );
            frame.render_widget(text, area);
            return;
        }
        let rows = self.models.iter().map(|info| {
            ratatui::widgets::Row::new(ModelRow::describing(info).into_cells())
                .style(self.theme.content())
        });

        let table = ratatui::widgets::Table::new(rows, Self::COLUMN_WIDTHS)
            .header(
                ratatui::widgets::Row::new(ModelRow::HEADINGS).style(self.theme.content_emphasis()),
            )
            .block(
                ratatui::widgets::Block::default()
                    .borders(ratatui::widgets::Borders::ALL)
                    .title(Self::TITLE)
                    .title_style(self.theme.title())
                    .border_style(self.theme.border())
                    .style(self.theme.content()),
            )
            .column_spacing(Self::COLUMN_SPACING)
            .highlight_style(self.theme.highlight())
            .highlight_symbol(Self::HIGHLIGHT_SYMBOL);

        frame.render_stateful_widget(table, area, &mut self.state);
    }

    fn first_selectable(&self) -> Option<usize> {
        self.models
            .iter()
            .position(|model| model.availability().is_available())
    }

    fn select_relative(&mut self, forward: bool) {
        let Some(current) = self.state.selected() else {
            self.state.select(self.first_selectable());
            return;
        };
        let len = self.models.len();
        if len == 0 {
            return;
        }
        for step in 1..=len {
            let candidate = if forward {
                (current + step) % len
            } else {
                (current + len - (step % len)) % len
            };
            if self.models[candidate].availability().is_available() {
                self.state.select(Some(candidate));
                return;
            }
        }
    }
}

impl ModelTableWidget {
    const COLUMN_WIDTHS: [Constraint; 6] = [
        Constraint::Min(Self::NAME_MIN_WIDTH),
        Constraint::Length(Self::QUANTIZATION_WIDTH),
        Constraint::Length(Self::SIZE_WIDTH),
        Constraint::Length(Self::PARAMETERS_WIDTH),
        Constraint::Length(Self::CONTEXT_WIDTH),
        Constraint::Length(Self::CAPABILITIES_WIDTH),
    ];
}

impl Default for ModelTableWidget {
    fn default() -> Self {
        Self::with_theme(Arc::new(GBadwolf))
    }
}

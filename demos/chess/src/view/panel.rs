use super::theme::{
    BACKGROUND, BLACK_PLAYER, BOARD_SIZE, BUTTON, BUTTON_HOVER, CARD, DARK, LOW_TIME, MUTED,
    PANEL_WIDTH, TEXT,
};
use chess_demo::{
    Board, ChessApp,
    match_state::Match,
    metrics::{Traffic, Transport},
};
use gpui::{
    Div, Font, FontFeatures, FontWeight, ScrollHandle, TextStyle, div, prelude::*, px, rgb,
};
use rust_use::prelude::HandleExt;
use std::time::Instant;

fn card() -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .p_3()
        .gap_2()
        .bg(rgb(CARD))
        .rounded_lg()
}

fn heading(label: &'static str) -> Div {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn tabular_font() -> Font {
    let mut font = TextStyle::default().font();
    font.features = FontFeatures(vec![("tnum".into(), 1)].into());
    font
}

fn clock_text(ms: u64) -> String {
    let seconds = ms / 1000;
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    if ms < 20_000 {
        let tenths = ms / 100 % 10;
        format!("{minutes}:{seconds:02}.{tenths}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn player_row(name: &str, ms: u64, tokens: u64, dot: u32, running: bool) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(if running { DARK } else { CARD }))
        .when(running, |row| row.bg(rgb(BUTTON)))
        .child(
            div()
                .flex_none()
                .size(px(10.))
                .rounded_full()
                .border_1()
                .border_color(rgb(MUTED))
                .bg(rgb(dot)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!("{tokens} tokens")),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_2xl()
                .font(tabular_font())
                .font_weight(FontWeight::SEMIBOLD)
                .when(running && ms < 30_000, |clock| {
                    clock.text_color(rgb(LOW_TIME))
                })
                .child(clock_text(ms)),
        )
}

fn match_card(state: &Match) -> Option<Div> {
    let white = state.white.as_deref()?;
    let black = state.black.as_deref()?;
    let (white_ms, black_ms) = state.remaining(Instant::now());
    Some(
        card()
            .flex_none()
            .child(player_row(
                black,
                black_ms,
                state.tokens_black,
                BLACK_PLAYER,
                state.running == Some('b'),
            ))
            .child(player_row(
                white,
                white_ms,
                state.tokens_white,
                TEXT,
                state.running == Some('w'),
            ))
            .children(state.status.as_ref().map(|status| {
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .line_clamp(3)
                    .child(status.clone())
            }))
            .children(state.result.as_ref().map(|result| {
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .line_clamp(2)
                    .child(result.clone())
            })),
    )
}

/// Run time since the counters were reset, frozen at the last request once the game is over.
fn elapsed(game: &ChessApp, finished: bool) -> Option<Div> {
    let elapsed = game.metrics.snapshot().elapsed(finished)?;
    Some(
        div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .font(tabular_font())
            .child(format!("{:.1} s", elapsed.as_secs_f64())),
    )
}

/// The move list takes whatever height the fixed cards leave and scrolls inside it.
fn moves(state: &Board, scroll: &ScrollHandle) -> Div {
    let history = state.history_san();
    let mut list = div()
        .id("move-list")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .text_sm();
    for (index, pair) in history.chunks(2).enumerate() {
        list = list.child(
            div()
                .flex()
                .py_0p5()
                .child(
                    div()
                        .w_10()
                        .text_color(rgb(MUTED))
                        .child(format!("{}.", index + 1)),
                )
                .children(pair.iter().map(|san| div().flex_1().child(san.clone()))),
        );
    }
    card()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(heading("Moves"))
        .child(list)
}

fn column(name: &'static str, traffic: Traffic, active: bool) -> Div {
    let latency = traffic.mean_latency();
    let time = if traffic.calls == 0 {
        "—".to_owned()
    } else if latency.as_millis() == 0 {
        format!("{} µs", latency.as_micros())
    } else {
        format!("{:.1} ms", latency.as_secs_f64() * 1000.)
    };
    let rows = [
        ("Calls", traffic.calls.to_string()),
        ("Bytes in", traffic.request_bytes.to_string()),
        ("Bytes out", traffic.reply_bytes.to_string()),
        ("≈Tokens", traffic.estimated_tokens().to_string()),
        ("Latency", time),
    ];
    let value_font = tabular_font();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .text_xs()
        .child(
            div()
                .pb_1()
                .border_b_2()
                .border_color(rgb(if active { DARK } else { BACKGROUND }))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .children(rows.into_iter().map(|(label, value)| {
            // Flex rows rather than a CSS grid: gpui 0.2.2 over-measures the height of a grid
            // of text cells, which made this card swallow the move list.
            div()
                .flex()
                .justify_between()
                .gap_2()
                .child(div().text_color(rgb(MUTED)).child(label))
                .child(div().font(value_font.clone()).child(value))
        }))
}

fn traffic(game: &ChessApp) -> Div {
    let metrics = game.metrics.clone();
    let view = metrics.snapshot();
    card()
        .flex_none()
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(heading("Agent traffic"))
                .child(
                    div()
                        .id("reset-metrics")
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .cursor_pointer()
                        .on_click(move |_, _, _| metrics.reset())
                        .child("Reset"),
                ),
        )
        .child(
            div()
                .flex()
                .gap_3()
                .child(column(
                    "rust-use",
                    view.native,
                    view.last == Some(Transport::Native),
                ))
                .child(column(
                    "Generic automation",
                    view.baseline,
                    view.last == Some(Transport::Baseline),
                )),
        )
}

pub(super) fn panel(
    state: &Board,
    game: &ChessApp,
    moves_scroll: &ScrollHandle,
    banner: Option<&str>,
) -> Div {
    let button = |enabled| {
        div()
            .flex_1()
            .rounded(px(8.))
            .py_2()
            .text_center()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .bg(rgb(BUTTON))
            .text_color(rgb(TEXT))
            .when_else(
                enabled,
                |b| b.cursor_pointer().hover(|s| s.bg(rgb(BUTTON_HOVER))),
                |b| b.opacity(0.4),
            )
    };
    let can_undo = state.can_undo();
    let match_card = game.match_state.read(match_card).flatten();
    let showing_match = match_card.is_some();
    div()
        .w(px(PANEL_WIDTH))
        .h(px(BOARD_SIZE))
        .p_4()
        .gap_3()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .mb_1()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .child("rust-use chess"),
                )
                .when(!showing_match, |header| {
                    header.child(match banner {
                        Some(banner) => div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(DARK))
                            .child(banner.to_owned()),
                        None => div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Agents play through behaviors, not pixels"),
                    })
                }),
        )
        .children(match_card)
        .child(
            card().flex_none().child(heading("Status")).child(
                div()
                    .flex()
                    .justify_between()
                    .items_baseline()
                    .child(div().text_lg().child(state.status_text()))
                    .children(elapsed(game, !state.can_play())),
            ),
        )
        .child(moves(state, moves_scroll))
        .when(!showing_match, |panel| panel.child(traffic(game)))
        .child(
            div()
                .flex_none()
                .flex()
                .gap_2()
                .child(
                    button(true)
                        .id("new-game")
                        .on_click(game.board.on_click("reset", ()))
                        .child("New game"),
                )
                .child(
                    button(can_undo)
                        .id("undo")
                        .when(can_undo, |b| b.on_click(game.board.on_click("undo", ())))
                        .child("Undo"),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::clock_text;

    #[test]
    fn clock_shows_tenths_below_twenty_seconds() {
        assert_eq!(clock_text(120_000), "2:00");
        assert_eq!(clock_text(20_000), "0:20");
        assert_eq!(clock_text(19_999), "0:19.9");
        assert_eq!(clock_text(9_400), "0:09.4");
        assert_eq!(clock_text(0), "0:00.0");
    }
}

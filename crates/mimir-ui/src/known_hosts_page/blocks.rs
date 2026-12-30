//! The blocks of the page: changed keys and known ones.

use super::*;

impl KnownHostsPage {
    fn button(
        &mut self,
        (stop, act): (Stop, Act),
        selector: String,
        label: String,
        tone: Tone,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.order.push(stop);
        let handle = self.handle(stop, cx);
        let action = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            );
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    pub(super) fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let again = self.button(
            (Stop::Again, Act::Refresh),
            "known-hosts-again".into(),
            t!("known_hosts.again").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        let back = self.button(
            (Stop::Back, Act::Close),
            "known-hosts-back".into(),
            t!("known_hosts.back").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        self.placed = self.order.len();
        page::band()
            .debug_selector(|| "known-hosts-band".into())
            .child(page::band_title(t!("known_hosts.title").into_owned()))
            .child(again)
            .child(back)
    }

    /// The host whose key changed: what it can mean, how to check it, the
    /// new fingerprint, every old one with its place, and what can be done
    /// about each.
    pub(super) fn changed_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(changed) = self.changed.clone() else {
            return;
        };
        let host = as_data(&changed.host);
        let title = said(t!("known_hosts.changed_title", host = host).into_owned())
            .text_color(rgb(TEXT))
            .font_weight(FontWeight::BOLD)
            .debug_selector(|| "known-hosts-changed".into());
        self.push(blocks, block().child(title));
        let means = said(t!("known_hosts.changed_means").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "known-hosts-means".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(means));
        self.push(
            blocks,
            block()
                .mt(m(PAD_SMALL))
                .child(said(t!("known_hosts.changed_check").into_owned())),
        );
        let sent = labelled(
            t!("known_hosts.sent").into_owned(),
            changed.sent.as_str().to_owned(),
        )
        .debug_selector(|| "known-hosts-sent".into());
        self.push(blocks, block().mt(m(PAD)).child(sent));
        let told_by = match changed.told_by {
            KeyToldBy::Handed => said(t!("known_hosts.sent_handed").into_owned())
                .debug_selector(|| "known-hosts-sent-handed".into()),
            KeyToldBy::Terminal => said(t!("known_hosts.sent_by_terminal").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-sent-by-terminal".into()),
        };
        self.push(blocks, block().mt(m(PAD_SMALL)).child(told_by));

        // The field stands once, under the new fingerprint, and only where
        // there is something of Mimir's to remove.
        if changed.old.iter().any(|old| old.own) {
            self.order.push(Stop::Typed);
            let field = div()
                .debug_selector(|| "known-hosts-typed".into())
                .w(m(FIELD_WIDTH))
                .max_w_full()
                .child(self.field.clone());
            let mismatch = self.mismatch.then(|| {
                said(t!("known_hosts.mismatch").into_owned())
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::BOLD)
                    .debug_selector(|| "known-hosts-mismatch".into())
            });
            let typed = block()
                .mt(m(PAD))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(said(
                    t!("known_hosts.type_end", count = HostKeyFingerprint::CHECKED).into_owned(),
                ))
                .child(field)
                .children(mismatch);
            self.push(blocks, typed);
        }
        for (row, old) in changed.old.iter().enumerate() {
            self.old_entry(blocks, row, &changed.host, old, window, cx);
        }
        if !changed.complete {
            let more = said(t!("known_hosts.incomplete").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-incomplete".into());
            self.push(blocks, block().mt(m(PAD)).child(more));
        }
        if changed.old.is_empty() {
            let connect = self.button(
                (Stop::Connect, Act::Connect),
                "known-hosts-connect".into(),
                t!("known_hosts.connect").into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            let done = block()
                .mt(m(PAD))
                .flex()
                .flex_col()
                .items_start()
                .gap(m(PAD_SMALL))
                .child(
                    said(t!("known_hosts.nothing_left").into_owned())
                        .text_color(rgb(TEXT))
                        .debug_selector(|| "known-hosts-nothing-left".into()),
                )
                .child(connect);
            self.push(blocks, done);
        }
    }

    /// One old entry of the host whose key changed, with what can be done
    /// about it.
    fn old_entry(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        row: usize,
        host: &str,
        old: &KnownHostKey,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let entry = block()
            .debug_selector(move || format!("known-hosts-old-{row}"))
            .mt(m(PAD))
            .flex()
            .flex_col()
            .items_start()
            .gap(m(PAD_SMALL))
            .child(labelled(
                t!("known_hosts.old").into_owned(),
                old.fingerprint.as_str().to_owned(),
            ))
            .child(div().child(place_text(old)));
        let entry = if old.own {
            let remove = self.button(
                (Stop::Old(row), Act::Remove(row)),
                format!("known-hosts-remove-{row}"),
                t!("known_hosts.remove").into_owned(),
                Tone::Plain,
                window,
                cx,
            );
            entry.child(remove)
        } else {
            let entry = entry.child(said(t!("known_hosts.not_ours").into_owned()));
            match removal_command(host, &old.file) {
                Some(command) => {
                    let copy = self.button(
                        (Stop::Old(row), Act::Copy(row)),
                        format!("known-hosts-copy-{row}"),
                        t!("known_hosts.copy").into_owned(),
                        Tone::Plain,
                        window,
                        cx,
                    );
                    entry
                        .child(
                            div()
                                .debug_selector(move || format!("known-hosts-command-{row}"))
                                .max_w_full()
                                .text_color(rgb(TEXT))
                                .child(command),
                        )
                        .child(copy)
                }
                None => entry,
            }
        };
        self.push(blocks, entry);
    }

    /// The keys of Mimir's own file, and apart from them what the other
    /// files say.
    pub(super) fn known_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(known) = self.known.clone() else {
            let reading = said(t!("known_hosts.reading").into_owned())
                .debug_selector(|| "known-hosts-reading".into());
            self.push(blocks, block().child(reading));
            return;
        };
        // Without a file of its own in this run the head says that it is
        // not there; the sentence under it says the same in words.
        let missing = crate::page_parts::head_standing(crate::page_parts::Status::Missing);
        let stands = known.own_file.is_none().then_some(missing);
        let title = t!("known_hosts.own_title").into_owned();
        let section = crate::page_parts::section_head(title, stands);
        self.push(blocks, block().child(section));
        let what = match &known.own_file {
            Some(file) => t!("known_hosts.own_what", file = as_data(file)),
            None => t!("known_hosts.own_nowhere"),
        };
        self.push(blocks, block().child(said(what.into_owned())));
        if known.own.is_empty() && known.own_file.is_some() {
            let none = said(t!("known_hosts.own_none").into_owned())
                .debug_selector(|| "known-hosts-own-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
        }
        for (row, key) in known.own.iter().enumerate() {
            let where_it_is = t!("known_hosts.line", line = key.line).into_owned();
            self.push(
                blocks,
                key_row(format!("known-hosts-own-{row}"), key, where_it_is),
            );
        }
        if known.other_lines > 0 {
            let lines = said(t!("known_hosts.other_lines", count = known.other_lines).into_owned())
                .debug_selector(|| "known-hosts-other-lines".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(lines));
        }
        // What is not as Mimir left it, below the keys it is about: the
        // user reads them, then says whether they are right.
        let differs = match known.own_check {
            KnownHostsCheck::AsSealed => None,
            KnownHostsCheck::Differs => Some((t!("known_hosts.own_differs"), true)),
            KnownHostsCheck::NotSealed => Some((t!("known_hosts.own_not_sealed"), true)),
            KnownHostsCheck::NotChecked => Some((t!("known_hosts.own_not_checked"), false)),
        };
        if let Some((words, can_confirm)) = differs {
            let words = said(words.into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-own-differs".into());
            self.push(blocks, block().mt(m(PAD)).child(words));
            if can_confirm && known.own_digest.is_some() {
                let confirm = self.button(
                    (Stop::Confirm, Act::Confirm),
                    "known-hosts-own-confirm".into(),
                    t!("known_hosts.own_confirm").into_owned(),
                    Tone::Plain,
                    window,
                    cx,
                );
                self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(confirm));
            }
        }

        // Where not everything could be read, the head says to look: the
        // sentence at the end of the section names what is missing.
        let look = crate::page_parts::head_standing(crate::page_parts::Status::Risky);
        let stands = (!known.unread.is_empty()).then_some(look);
        let title = t!("known_hosts.others_title").into_owned();
        let section = crate::page_parts::section_head(title, stands);
        self.push(blocks, block().child(section));
        self.push(
            blocks,
            block().child(said(t!("known_hosts.others_what").into_owned())),
        );
        if known.others.is_empty() {
            let none = said(t!("known_hosts.others_none").into_owned())
                .debug_selector(|| "known-hosts-others-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
        }
        for (row, key) in known.others.iter().enumerate() {
            self.push(
                blocks,
                key_row(format!("known-hosts-other-{row}"), key, place_text(key)),
            );
        }
        if !known.unread.is_empty() {
            let names: Vec<String> = known.unread.iter().map(|name| as_data(name)).collect();
            let unread = said(t!("known_hosts.unread", names = names.join(", ")).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-unread".into());
            self.push(blocks, block().mt(m(PAD)).child(unread));
        }
    }
}

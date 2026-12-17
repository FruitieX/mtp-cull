use super::*;

impl App {
    pub(super) fn filmstrip(&mut self, ui: &mut egui::Ui, position: Position) {
        #[cfg(feature = "ui-smoke")]
        {
            self.reel_cells.clear();
            self.reel_previews.clear();
            self.reel_menu_items.clear();
        }
        let grid = self.settings.reel_grid;
        let side = position.is_side();
        let vertical = grid || side;
        let palette = theme::DecisionPalette::new(self.settings.colourblind);
        let height = ui.available_height().max(70.0);
        let Some(session) = &self.session else {
            return;
        };
        let bindings = &self.settings.bindings;
        let button_text = |label: &str, command| {
            let key = COMMANDS
                .iter()
                .find(|s| s.command == command)
                .map(|s| bindings.get(s.id).map_or(s.key, String::as_str))
                .unwrap_or_default();
            format!("{label} [{key}]")
        };
        let mut pins = HashSet::new();
        let mut uploaded = 0;
        let mut upload_bytes = 0;
        let mut chosen = None;
        let mut context_target = None;
        let mut context_command = None;
        let mut select_burst = None;
        let mut open_burst = None;
        let mut ai_setup = false;
        let mut restore_ai = false;
        let follow = std::mem::take(&mut self.reel_follow);
        let scroll = if vertical {
            egui::ScrollArea::vertical()
        } else {
            egui::ScrollArea::horizontal()
        };
        // Map a normal wheel onto the only enabled axis (including Shift+wheel).
        ui.style_mut().always_scroll_the_only_direction = true;
        let result = scroll.id_salt(("reel", grid, position))
            .auto_shrink([false, false])
            .animated(false)
            .wheel_scroll_multiplier(egui::Vec2::splat(self.settings.reel_scroll_speed.clamp(0.25, 8.0)))
            .show_viewport(ui, |ui, viewport| {
                // Compute against the actual scrolling viewport, after any scrollbar
                // space has been reserved, so complete grid rows fill its width.
                let width = ui.available_width();
                let layout = if grid {
                    crate::reel::Layout::fitted_grid(width, self.settings.reel_thumbnail_size, self.visible.len())
                } else {
                    let card_width = if side {
                        (width - 8.0).clamp(100.0, 1024.0)
                    } else {
                        ((height - 40.0) * 1.5).clamp(100.0, 540.0)
                    };
                    let columns = if side { 1 } else { self.visible.len().max(1) };
                    crate::reel::Layout {
                        columns, count: self.visible.len(),
                        cell: egui::vec2(card_width + 8.0, if vertical { card_width / 1.5 + 48.0 } else { height - 10.0 }),
                    }
                };
                let columns = layout.columns;
                let card_width = layout.cell.x - 8.0;
                let previous = self.reel_layout;
                let geometry_changed = previous != Some((columns, layout.cell)) || self.reel_viewport.size() != viewport.size();
                let active = self.visible.iter().position(|i| *i == self.selected);
                let mut offset = viewport.min.to_vec2();
                if follow {
                    if let Some(index) = active { offset = layout.follow_offset(offset, viewport.size(), index, vertical); }
                } else if geometry_changed && let Some((columns, cell)) = previous {
                    let previous = crate::reel::Layout { columns, cell, count: layout.count };
                    offset = layout.reflow_offset(&previous, self.reel_viewport, viewport.size(), active, vertical);
                }
                self.reel_layout = Some((columns, layout.cell));
                let total = if vertical {
                    egui::vec2(ui.available_width(), self.visible.len().div_ceil(columns) as f32 * layout.cell.y)
                } else { egui::vec2(self.visible.len() as f32 * layout.cell.x, layout.cell.y) };
                ui.set_min_size(total);
                // Paint with the new offset immediately; egui applies the matching
                // state change at the end of the scroll area. This avoids a frame
                // with the new card geometry and the old scroll position.
                let correction = viewport.min.to_vec2() - offset;
                ui.scroll_with_delta(correction);
                let origin = ui.min_rect().min.to_vec2() + correction;
                let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO + offset, viewport.size());
                for position in layout.range(viewport, vertical) {
                    let index = self.visible[position];
                    let shot = &session.shots[index];
                    let rect = layout.rect(position).translate(origin);
                    #[cfg(feature = "ui-smoke")]
                    self.reel_cells.push((index, rect));
                    let response = ui.interact(rect, ui.scope_id().with(("shot", index)), egui::Sense::click());
                    if response.clicked() {
                        let modifiers = ui.input(|i| i.modifiers);
                        chosen = Some((index, modifiers.command || modifiers.ctrl, modifiers.shift));
                    }
                    if response.secondary_clicked() { context_target = Some(index); }
                    let selected = self.reel_selection.indices.contains(&index);
                    let burst=self.burst_groups.get(&index).copied();
                    if burst.is_some() && self.workspace.collapse && response.double_clicked(){open_burst=Some((index,false));}
                    response.context_menu(|ui| {
                        ui.label(egui::RichText::new(&shot.name).strong());
                        ui.label(format!("{} image(s) selected", if selected { self.reel_selection.indices.len() } else { 1 }));
                        ui.separator();
                        for (label, command) in [("Keep", Command::Keep), ("Reject", Command::Reject), ("Unreviewed", Command::Clear)] {
                            let item = theme::icon_button(ui, &button_text(label, command), theme::command_icon(command).unwrap());
                            #[cfg(feature = "ui-smoke")]
                            self.reel_menu_items.push((command, item.rect));
                            if item.clicked() {
                                context_target = Some(index);
                                context_command = Some(command);
                                ui.close();
                            }
                        }
                        ui.separator();
                        if let Some(id)=burst {
                            let count=self.workspace.members.get(&id).map_or(1,Vec::len);
                            if self.workspace.collapse && ui.button(if self.workspace.expanded.contains(&id){"Collapse burst"}else{"Expand burst"}).clicked(){open_burst=Some((index,false));ui.close();}
                            if count>1 && ui.button("Compare burst at 100%").on_hover_text("Pin this frame and step through the burst with synchronized zoom and focus peaking.").clicked(){open_burst=Some((index,true));ui.close();}
                            if ui.button(format!("Select burst B{id} ({count})")).clicked(){
                                select_burst=Some(index);
                                ui.close();
                            }
                        }
                        if ui.add_enabled(self.ai_scan.is_none(),egui::Button::new("AI cull…")).clicked(){
                            context_target=Some(index);
                            ai_setup=true;
                            ui.close();
                        }
                        let manual=|i:usize|session.shots[i].review_asset(self.media_filter,self.settings.link_raw).and_then(|a|a.ai.as_ref()).is_some_and(|c|c.manual);
                        let can_restore=if selected {self.reel_selection.indices.iter().copied().any(manual)}else{manual(index)};
                        if can_restore && ui.button("Use AI scores").on_hover_text("Return manually overridden shots to AI control, using their saved thresholds.").clicked(){
                            context_target=Some(index);
                            restore_ai=true;
                            ui.close();
                        }
                        ui.separator();
                        for (label, command) in [("Pin as A", Command::Pin), ("Strip / grid", Command::ReelMode), ("Select all", Command::SelectAll), ("Clear selection", Command::DeselectAll)] {
                            let item = theme::icon_button(ui, &button_text(label, command), theme::command_icon(command).unwrap());
                            #[cfg(feature = "ui-smoke")]
                            self.reel_menu_items.push((command, item.rect));
                            if item.clicked() {
                                context_target = Some(index);
                                context_command = Some(command);
                                ui.close();
                            }
                        }
                        if let Some(path) = shot.display_preview() && ui.button("Copy preview path").clicked() {
                            ui.ctx().copy_text(path.display().to_string());
                            ui.close();
                        }
                    });
                    let decision = shot.decision(shot.review_kind(self.media_filter), self.settings.link_raw);
                    let color = palette.color(decision);
                    ui.painter().rect_filled(rect, 6.0, if selected { palette.selection_bg } else { theme::SURFACE });
                    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(if index == self.selected { 3.0 } else { 1.5 }, color), egui::StrokeKind::Inside);
                    if selected {
                        // Editing selection is distinct from the decision palette.
                        ui.painter().rect_stroke(rect.expand(2.0), 7.0, egui::Stroke::new(1.5, palette.selection), egui::StrokeKind::Outside);
                    }
                    if let Some(path) = shot.display_preview() {
                        let edge = ((card_width * ui.ctx().pixels_per_point()) as u32).div_ceil(128) * 128;
                        let key = Key::fit(path.to_owned(), edge.clamp(128, 1024));
                        pins.insert(key.clone());
                        self.thumbnail_tick += 1;
                        self.thumbnail_ticks.insert(key.clone(), self.thumbnail_tick);
                        self.demands.push((key.clone(), 3));
                        self.demands.push((Key::fit(path.to_owned(), crate::image_cache::QUICK_PREVIEW_EDGE), 3));
                        if !self.thumbnails.contains_key(&key) && let Some((loaded, picture)) = self.cache.preview(&key, true)
                            && let Some(rank) = loaded.preview_rank(&key, true)
                            && !self.thumbnails.keys().any(|candidate| candidate.preview_rank(&key, true).is_some_and(|candidate_rank| candidate_rank >= rank)) {
                            let bytes = picture.image.pixels().len() * 4;
                            if uploaded < 4 && upload_bytes + bytes <= 8 * 1024 * 1024 {
                                self.thumbnails.insert(loaded, ui.ctx().load_texture(format!("thumb:{}:{edge}", path.display()), picture.image.clone(), egui::TextureOptions::LINEAR));
                                uploaded += 1;
                                upload_bytes += bytes;
                            } else { ui.ctx().request_repaint(); }
                        }
                        let displayed = if self.thumbnails.contains_key(&key) { Some(key.clone()) } else { self.thumbnails.keys()
                            .filter_map(|candidate| candidate.preview_rank(&key, true).map(|rank| (candidate, rank)))
                            .max_by_key(|(_, rank)| *rank).map(|(candidate, _)| candidate.clone()) };
                        if let Some(displayed) = displayed && let Some(texture) = self.thumbnails.get(&displayed) {
                            #[cfg(feature = "ui-smoke")]
                            self.reel_previews.push((index, displayed.clone()));
                            pins.insert(displayed.clone());
                            self.thumbnail_ticks.insert(displayed, self.thumbnail_tick);
                            let area = egui::Rect::from_min_max(rect.min + egui::vec2(6.0, 6.0), rect.max - egui::vec2(6.0, 40.0));
                            let size = texture.resolution_vec2();
                            let scale = (area.width() / size.x).min(area.height() / size.y);
                            ui.painter().image(texture.id(), egui::Rect::from_center_size(area.center(), size * scale), egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        }
                    } else if shot.has(Kind::Video) && self.preview_failures.contains(&shot.id) {
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "No thumbnail", egui::FontId::proportional(11.0), theme::MUTED);
                    }
                    if let Some(id)=burst {
                        // Continue the band through the gap only for adjacent members on this row.
                        let continues=|p:usize| p/columns==position/columns && self.visible.get(p).is_some_and(|i|self.burst_groups.get(i)==Some(&id));
                        let left=if position>0 && continues(position-1){rect.left()-4.0}else{rect.left()+6.0};
                        let right=if continues(position+1){rect.right()+4.0}else{rect.right()-6.0};
                        let band=egui::Rect::from_min_max(egui::pos2(left,rect.bottom()-39.0),egui::pos2(right,rect.bottom()-36.0));
                        ui.painter().rect_filled(band,0.0,theme::BURST_COLORS[(id as usize-1)%theme::BURST_COLORS.len()]);
                    }
                    let name = ui.painter().layout(shot.name.clone(), egui::FontId::proportional(12.0), theme::TEXT, rect.width() - 16.0);
                    ui.painter().with_clip_rect(rect).galley(rect.left_bottom() + egui::vec2(8.0, -34.0), name, theme::TEXT);
                    let ai=shot.review_asset(self.media_filter,self.settings.link_raw).and_then(|asset|asset.ai.as_ref());
                    if let Some(choice)=ai {
                        let rating=&choice.rating;
                        let label=format!("AI {}%",rating.confidence);
                        let galley=ui.painter().layout_no_wrap(label,egui::FontId::proportional(11.0),palette.color(rating.decision));
                        let pos=rect.left_top()+egui::vec2(8.0,7.0);
                        ui.painter().rect_filled(egui::Rect::from_min_size(pos,galley.size()).expand(3.0),3.0,theme::BACKGROUND);
                        ui.painter().galley(pos,galley,theme::TEXT);
                    }
                    let mut badges=Vec::new();
                    if shot.has(Kind::Video) {badges.push(shot.duration_ms.map_or("VIDEO".into(),crate::media::clock));}
                    if shot.has(Kind::Raw) {badges.push("RAW".into());}
                    if shot.protected {badges.push("Locked".into());}
                    if shot.preview().is_none() && shot.has(Kind::Jpeg) {badges.push("Pending".into());}
                    if !badges.is_empty() {
                        let galley=ui.painter().layout_no_wrap(badges.join(" · "),egui::FontId::proportional(10.),theme::TEXT);
                        let pos=rect.left_bottom()+egui::vec2(7.,-54.);
                        ui.painter().rect_filled(egui::Rect::from_min_size(pos,galley.size()).expand(2.),2.,theme::BACKGROUND);
                        ui.painter().galley(pos,galley,theme::TEXT);
                    }
                    let detail = format!("{}{}{}{}",
                        burst.and_then(|id|self.workspace.members.get(&id).map(|members| {
                            if self.workspace.collapse && self.workspace.compare.is_none() && !self.workspace.expanded.contains(&id) {format!("B{id} ×{} · ",members.len())}
                            else {format!("B{id} {}/{} · ",members.iter().position(|&i|i==index).unwrap_or_default()+1,members.len())}
                        })).unwrap_or_default(),
                        if self.pinned == Some(index) { "A · " } else { "" },
                        if shot.conflict() { "PAIR CONFLICT" } else { decision.label() },
                        if ai.is_some_and(|c|c.manual) {" · manual"} else {""});
                    ui.painter().with_clip_rect(rect).text(rect.left_bottom() + egui::vec2(8.0, -6.0), egui::Align2::LEFT_BOTTOM, detail, egui::FontId::proportional(11.0), if shot.conflict() { palette.reject } else { color });
                    if selected {
                        let mark = rect.right_top() + egui::vec2(-12.0, 12.0);
                        ui.painter().circle_filled(mark, 7.0, palette.selection);
                        ui.painter().line_segment([mark + egui::vec2(-3.0, 0.0), mark + egui::vec2(-1.0, 2.0)], egui::Stroke::new(1.5, theme::BACKGROUND));
                        ui.painter().line_segment([mark + egui::vec2(-1.0, 2.0), mark + egui::vec2(3.0, -2.0)], egui::Stroke::new(1.5, theme::BACKGROUND));
                    }
                    let mut suggestion = String::new();
                    if let Some(choice) = ai {
                        suggestion = format!("AI suggestion: {} · {}% confidence · {}% threshold{}\n",
                            choice.rating.decision.label(), choice.rating.confidence, choice.minimum,
                            if choice.manual { " · manual override" } else { "" });
                        let detail=choice.rating.detail();
                        if !detail.is_empty() {suggestion.push_str(&detail);suggestion.push('\n');}
                        if let Some(reason) = &choice.rating.reason {
                            suggestion.push_str(reason);
                            suggestion.push('\n');
                        }
                    }
                    response.on_hover_text(format!("{suggestion}{}\nCtrl-click: toggle selection · Shift-click: range\nRight-click: actions", shot.assets.iter().map(|a| format!("{} · {} · {} bytes", a.name, a.kind.label(), a.size)).collect::<Vec<_>>().join("\n")));
                }
            });
        self.reel_viewport = egui::Rect::from_min_size(
            egui::Pos2::ZERO + result.state.unclamped_offset(),
            result.inner_rect.size(),
        );
        self.reel_clip = result.inner_rect;
        if let Some((index, toggle, range)) = chosen {
            self.reel_selection
                .click(index, &self.visible, toggle, range);
            self.selected = index;
            self.canvas.active_a = false;
        }
        if let Some(index) = context_target {
            if !self.reel_selection.indices.contains(&index) {
                self.reel_selection.single(index);
            }
            self.selected = index;
            self.canvas.active_a = false;
        }
        if let Some((index, compare)) = open_burst {
            self.show_burst(index, compare);
        }
        if let Some(index) = select_burst {
            self.select_burst(index);
        }
        if ai_setup {
            self.include_scored = false;
            self.ai_setup = Some(self.settings.ai_options);
        }
        if restore_ai {
            self.restore_ai();
        }
        if let Some(command) = context_command {
            self.command(command);
        }
        let budget = (self.settings.gpu_cache_mib * 1024 * 1024 / 4).max(16 * 1024 * 1024);
        let mut bytes = self
            .thumbnails
            .values()
            .map(|t| t.resolution()[0] * t.resolution()[1] * 4)
            .sum::<usize>();
        while self.thumbnails.len() > 256 || bytes > budget {
            let oldest = self
                .thumbnail_ticks
                .iter()
                .filter(|(key, _)| !pins.contains(*key))
                .min_by_key(|(_, tick)| *tick)
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest {
                if let Some(texture) = self.thumbnails.remove(&key) {
                    bytes -= texture.resolution()[0] * texture.resolution()[1] * 4;
                }
                self.thumbnail_ticks.remove(&key);
            } else {
                break;
            }
        }
    }
}

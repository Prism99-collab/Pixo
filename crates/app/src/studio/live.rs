use super::*;

impl Studio {
    pub(super) fn live(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, s: &Snapshot) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let src = s
            .outputs
            .iter()
            .find(|d| d.id == self.source && d.id != s.output_id);
        let available = s
            .outputs
            .iter()
            .any(|d| !d.id.is_empty() && d.id != s.output_id);
        let active = self
            .player
            .as_ref()
            .filter(|p| matches!(p.status(), LIVE | READY | route::START));
        let running = active.filter(|p| p.live_source.is_some());
        let key = id("live.input");
        let color_in = color(th, 0.);
        let color_out = color(th, 1.);
        for (i, (label, tint)) in [("1   From app", color_in), ("2   Listen on", color_out)]
            .into_iter()
            .enumerate()
        {
            ui.cv.text(
                label,
                at(i as f32 * 216., 0., 192., 16.),
                &th.title(11.).color(tint).middle(),
            );
        }
        let a = at(0., 19., 192., 29.);
        let b = at(216., 19., 192., 29.);
        let from = src.map_or(
            if available {
                "Choose source"
            } else {
                "No spare output"
            },
            |d| d.name.as_str(),
        );
        ui.push_disabled(!available || running.is_some());
        let hit = capsule(ui, th, key, a, &format!("{from}  ▾"), Tone::Plain);
        ui.pop();
        if hit.clicked && running.is_none() && available {
            self.sources = s
                .outputs
                .iter()
                .filter(|d| d.id != s.output_id)
                .map(|d| d.id.clone())
                .collect();
            cx.menu.open(
                ui,
                key,
                a,
                s.outputs
                    .iter()
                    .filter(|d| d.id != s.output_id)
                    .map(|d| MenuItem::new(&d.name).checked(d.id == self.source))
                    .collect(),
            );
        }
        if let Some(id) = cx
            .menu
            .picked(key)
            .and_then(|i| self.sources.get(i))
            .filter(|_| running.is_none())
        {
            self.source.clone_from(id);
            self.route_changed = false;
            self.problem = false;
            ui.animate();
        }
        ui.cv.text(
            "→",
            at(192., 19., 24., 29.),
            &th.text_dim(15.).center().middle(),
        );
        let output = if s.has_output {
            s.output_name.as_str()
        } else {
            "No output"
        };
        if capsule(ui, th, id("live.output"), b, output, Tone::Plain).clicked {
            self.tab = 0;
            ui.animate();
        }
        let levels = running.map_or([0.; 2], Session::levels);
        for (i, (slot, tint)) in [(a, color_in), (b, color_out)].into_iter().enumerate() {
            let track = rect(slot.x + 3., slot.bottom() + 6., slot.w - 6., 3.);
            ui.cv.fill_rrect(track, 1.5, th.ink.a(0.12));
            let width = track.w * levels[i].sqrt();
            if width > 0.5 {
                ui.cv
                    .fill_rrect(rect(track.x, track.y, width, 3.), 1.5, tint);
            }
        }
        let status = if self.route_changed {
            "Device changed · Live stopped"
        } else if self
            .player
            .as_ref()
            .is_some_and(|p| p.live_source.is_some() && p.status() == FAILED)
        {
            "Route failed · check shared mode"
        } else if let Some(p) = running {
            match p.status() {
                route::START => "Connecting…",
                READY => "Monitoring paused",
                _ if levels[0] < 0.0001 => "Waiting for sound on the source",
                _ if s.muted || s.volume == 0. => "Output muted · check Mixer",
                _ if cx.settings.audio_fx.bypass => "Signal detected · effects bypassed",
                _ => "Signal detected · effects active",
            }
        } else if active.is_some() {
            "Stop the player before starting Live"
        } else if !available {
            "Two playback devices required"
        } else {
            "Monitor a spare output"
        };
        ui.cv.text(
            status,
            at(0., 65., 408., 19.),
            &th.title(12.).middle().trim(),
        );
        let guide = if !available {
            "Connect another output or a virtual cable. One device alone can play local files with effects."
        } else if running.is_some() {
            "All sound on the source is monitored. Adjust EQ, Tone or Effects. To finish, restore the app’s output in Windows."
        } else {
            "In Windows, send the app to the source above. Keep that device physically quiet to avoid hearing both outputs."
        };
        ui.cv
            .text(guide, at(0., 88., 406., 41.), &th.text_dim(11.5).wrap());
        ui.cv.fill_rect(at(0., 132., 408., 1.), th.line);
        if capsule(
            ui,
            th,
            id("live.mixer"),
            at(0., 140., 140., 32.),
            "Windows mixer",
            Tone::Plain,
        )
        .clicked
        {
            crate::search_page::launch("ms-settings:apps-volume");
        }
        if capsule(
            ui,
            th,
            id("live.refresh"),
            at(146., 140., 95., 32.),
            "Refresh",
            Tone::Plain,
        )
        .clicked
        {
            if let Some(audio) = &self.audio {
                audio.refresh_devices();
            }
        }
        let button = at(247., 140., 161., 32.);
        if active.is_some() {
            if capsule(
                ui,
                th,
                id("live.end"),
                button,
                if running.is_some() {
                    "Stop live"
                } else {
                    "Stop player"
                },
                Tone::Selected,
            )
            .clicked
            {
                self.player = None;
                ui.animate();
            }
            ui.wake_in(0.08);
        } else {
            let can = s.has_output
                && src.is_some_and(|d| d.id == self.source && !d.id.is_empty())
                && self.pick.is_none();
            ui.push_disabled(!can);
            let start =
                capsule(ui, th, id("live.start"), button, "Start live", Tone::Accent).clicked;
            ui.pop();
            if can && start && self.audio.is_some() {
                self.routed.clone_from(&s.output_id);
                self.problem = false;
                self.route_changed = false;
                self.player = Some(Session::bridge(
                    self.source.clone(),
                    self.routed.clone(),
                    cx.settings.audio_fx,
                ));
                ui.animate();
            }
        }
    }
}

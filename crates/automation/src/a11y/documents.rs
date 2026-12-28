use super::{Args, Automation, Result, ToolError, Value, child, failed, json, unused, write_atomic};

impl Automation {
    pub(crate) fn doc_export_office(&self, a: &Args) -> Result<Value> {
        let path = self.resolve(a.str("path")?, true)?;
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let format = nanopdf_engine::compare::OfficeFormat::from_extension(&ext)
            .ok_or_else(|| ToolError::InvalidArgs(format!("unsupported extension {ext:?} (docx, pptx, html, rtf or md)")))?;
        let export = self.doc_to_copy(a)?.export_office_checked(format);
        write_atomic(&path, &export.bytes)?;
        // Text left out to keep a hostile page bounded is said, not silent (#3120).
        let truncated: Vec<usize> = export.truncated_pages.iter().map(|p| p.saturating_add(1)).collect();
        let mut out = json!({ "path": path.to_string_lossy(), "bytes": export.bytes.len(), "format": format.extension(),
            "truncated": !truncated.is_empty(), "truncated_pages": truncated });
        if !export.truncated_pages.is_empty() {
            use nanopdf_engine::compare::{MAX_FORM_DEPTH, MAX_FORM_VISITS};
            out["warnings"] = json!([format!(
                "pictures past what one export may hold or decode, or forms nested more than {MAX_FORM_DEPTH} deep, or past the first {MAX_FORM_VISITS} forms of a page (forms the page draws itself count too), were left out on the pages in truncated_pages: their text and images are missing from the export, although the viewer may still show them"
            )]);
        }
        Ok(out)
    }

    fn pdfa_level(&self, a: &Args) -> Result<nanopdf_engine::pdfa::Level> {
        let l = a.opt_str("level")?.unwrap_or("2b");
        nanopdf_engine::pdfa::Level::from_id(l).ok_or_else(|| ToolError::InvalidArgs(format!("unknown PDF/A level {l:?} (2b or 3b)")))
    }

    pub(crate) fn pdfa_verify(&self, a: &Args) -> Result<Value> {
        let level = self.pdfa_level(a)?;
        let doc = self.doc(a)?;
        let issues: Vec<Value> = doc
            .pdfa_verify(level)
            .iter()
            .map(|i| json!({ "clause": i.clause, "message": i.message, "page": i.page.map(|p| p + 1), "fixable": i.fixable }))
            .collect();
        let d = doc.standards();
        Ok(json!({
            "level": level.label(),
            "compliant": issues.is_empty(),
            "issues": issues,
            "declared": { "pdfa": d.pdfa.map(|(p, c)| format!("PDF/A-{p}{}", c.to_lowercase())), "pdfua": d.pdfua, "output_intents": d.output_intents },
        }))
    }

    pub(crate) fn print_readiness(&self, a: &Args) -> Result<Value> {
        let report = self.doc(a)?.print_readiness();
        let findings: Vec<Value> =
            report.findings.iter().map(|f| json!({ "id": f.id, "severity": f.severity, "message": f.message, "page": f.page })).collect();
        let pages: Vec<Value> = report
            .pages
            .iter()
            .map(|p| {
                json!({
                    "page": p.page,
                    "media_mm": p.media_mm,
                    "crop_mm": p.crop_mm,
                    "trim_mm": p.trim_mm,
                    "bleed_mm": p.bleed_mm,
                    "trim_set": p.trim_set,
                    "bleed_set": p.bleed_set,
                    "bleed_margin_mm": p.bleed_margin_mm,
                })
            })
            .collect();
        let images: Vec<Value> = report
            .images
            .iter()
            .map(|image| {
                json!({
                    "page": image.page,
                    "name": image.name,
                    "ppi": image.ppi,
                    "pixels": image.pixels,
                    "size_mm": image.size_mm,
                })
            })
            .collect();
        let pdfa: Vec<Value> = report
            .pdfa_issues
            .iter()
            .map(|issue| json!({ "clause": issue.clause, "message": issue.message, "page": issue.page.map(|p| p + 1) }))
            .collect();
        Ok(json!({
            "text": report.text(),
            "findings": findings,
            "pages": pages,
            "images": images,
            "output_intents": report.output_intents,
            "fonts_not_embedded": report.fonts_not_embedded,
            "pdfa_issues": pdfa,
            "resolution_unknown": report.resolution_unknown,
        }))
    }

    pub(crate) fn pdfa_convert(&mut self, a: &Args) -> Result<Value> {
        let level = self.pdfa_level(a)?;
        let id = self.doc(a)?.id;
        self.session.apply(id, nanopdf_engine::Edit::ConvertPdfA { level }).map_err(failed)?;
        self.pdfa_verify(a)
    }

    pub(crate) fn action_list(&self) -> Result<Value> {
        use nanopdf_engine::actions::{Step, builtin};
        let step_json = |s: &Step| json!({ "step": s.id(), "arg": s.arg() });
        let actions: Vec<Value> = builtin()
            .iter()
            .map(|a| json!({ "name": a.name, "description": a.description, "steps": a.steps.iter().map(step_json).collect::<Vec<_>>() }))
            .collect();
        let steps: Vec<Value> = Step::all().iter().map(|s| json!({ "step": s.id(), "label": s.label(), "takes_arg": s.arg().is_some() })).collect();
        Ok(json!({ "actions": actions, "steps": steps }))
    }

    pub(crate) fn action_run(&mut self, a: &Args) -> Result<Value> {
        use nanopdf_engine::actions::{Action, Step, builtin, run_on};
        let action = if let Some(name) = a.opt_str("action")? {
            builtin()
                .into_iter()
                .find(|x| x.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| ToolError::InvalidArgs(format!("no built-in action {name:?}")))?
        } else {
            let items = a.get("steps").and_then(Value::as_array).ok_or_else(|| ToolError::InvalidArgs("give action or steps".into()))?;
            let steps = items
                .iter()
                .map(|it| {
                    let id = it["step"].as_str().unwrap_or("");
                    Step::from_id(id, it["arg"].as_str().unwrap_or("")).ok_or_else(|| ToolError::InvalidArgs(format!("unknown step {id:?}")))
                })
                .collect::<Result<Vec<_>>>()?;
            Action { name: "Custom".into(), description: String::new(), steps, builtin: false }
        };
        let folder = self.resolve(a.str("folder")?, true)?;
        std::fs::create_dir_all(&folder).map_err(|e| failed(e.to_string()))?;
        let mut out = Vec::new();
        for p in a.strs("paths")? {
            let name = std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
            let result = self
                .resolve(p, false)
                .map_err(|e| e.to_string())
                .and_then(|src| crate::read_input_bytes(&src).map_err(|e| e.to_string()))
                .and_then(|bytes| run_on(&action, &name, std::sync::Arc::new(bytes), |_, _| {}));
            out.push(match result {
                Ok(r) => {
                    let target = child(&folder, &name);
                    let target = if target.exists() {
                        let stem =
                            std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
                        unused(&folder, &stem)
                    } else {
                        target
                    };
                    if target.exists() {
                        return Err(failed(format!("{}: no unused output name available", target.display())));
                    }
                    write_atomic(&target, &r.bytes)?;
                    json!({ "path": p, "output": target.to_string_lossy(), "log": r.log })
                }
                Err(e) => json!({ "path": p, "error": e }),
            });
        }
        Ok(json!({ "action": action.name, "files": out }))
    }

    fn compare_ids(&self, a: &Args) -> Result<(nanopdf_engine::DocId, nanopdf_engine::DocId)> {
        let new = self.doc(a)?.id;
        let other = a.int("other")?;
        let old = u64::try_from(other)
            .ok()
            .and_then(|o| self.session.get(nanopdf_engine::DocId(o)))
            .map(|d| d.id)
            .ok_or_else(|| ToolError::InvalidArgs(format!("no open document {other}")))?;
        Ok((old, new))
    }

    fn compare_mode(a: &Args<'_>) -> Result<&'static str> {
        match a.opt_str("mode")?.unwrap_or("local") {
            "local" => Ok("local"),
            "nanodoc" => Ok("nanodoc"),
            other => Err(ToolError::InvalidArgs(format!("mode must be local or nanodoc, not {other}"))),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_nanodoc_compare(
        &mut self,
        old: nanopdf_engine::DocId,
        new: nanopdf_engine::DocId,
        a: &Args,
    ) -> Result<(nanopdf_engine::compare::NanoDocComparison, &'static str)> {
        if a.opt_bool("accept_upload")? != Some(true) {
            return Err(ToolError::InvalidArgs("pass accept_upload: true to send both saved PDFs to the configured NanoDoc gateway".into()));
        }
        let force = a.opt_bool("force")?.unwrap_or(false);
        let cache = self.checked_nanodoc_diff_cache()?;
        let settings = self
            .nanodoc_account
            .as_ref()
            .filter(|account| account.signed_in())
            .map(nanopdf_engine::nanodoc::NanoDocAccountSession::compare_settings)
            .unwrap_or_else(|| self.nanodoc_settings.clone());
        let scope = self
            .nanodoc_account
            .as_ref()
            .filter(|account| account.signed_in())
            .map(|account| account.cache_scope().to_owned())
            .unwrap_or_else(|| nanopdf_engine::nanodoc::NanoDocCache::credential_scope(&settings.access_token));
        let job = self
            .session
            .nanodoc_diff_job(old, new, settings)
            .map_err(failed)?
            .with_auth(self.nanodoc_account.as_ref().and_then(nanopdf_engine::nanodoc::NanoDocAccountSession::auth))
            .with_cache(cache, scope, force);
        let old_generation = self.session.get(old).ok_or_else(|| failed("no such document"))?.edit_generation();
        let new_generation = self.session.get(new).ok_or_else(|| failed("no such document"))?.edit_generation();
        let cached =
            job.run_cached_detailed_with_progress(nanopdf_engine::nanodoc::DiffProgress::default(), None).map_err(|error| failed(error.message))?;
        let resolved = self
            .session
            .resolve_nanodoc_diff_with_rotations(old, new, cached.data, &cached.left_rotations, &cached.right_rotations)
            .map_err(failed)?;
        self.nanodoc_comparisons.insert((old, new), crate::CachedNanoDocComparison { comparison: resolved.clone(), old_generation, new_generation });
        Ok((resolved, cached.source))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn nanodoc_comparison_for_use(
        &mut self,
        old: nanopdf_engine::DocId,
        new: nanopdf_engine::DocId,
        a: &Args,
    ) -> Result<nanopdf_engine::compare::NanoDocComparison> {
        let old_gen = self.session.get(old).map(|d| d.edit_generation());
        let new_gen = self.session.get(new).map(|d| d.edit_generation());
        if let Some(cached) = self.nanodoc_comparisons.get(&(old, new)) {
            if Some(cached.old_generation) == old_gen && Some(cached.new_generation) == new_gen {
                return Ok(cached.comparison.clone());
            }
            self.nanodoc_comparisons.remove(&(old, new));
            if a.opt_bool("accept_upload")? != Some(true) {
                return Err(failed(
                    "NanoDoc comparison is out of date after editing a document; save both documents and re-run doc_compare (or pass accept_upload: true)",
                ));
            }
        }
        Ok(self.run_nanodoc_compare(old, new, a)?.0)
    }

    pub(crate) fn doc_compare(&mut self, a: &Args) -> Result<Value> {
        use nanopdf_engine::compare::Kind;
        let (old, new) = self.compare_ids(a)?;
        let limit = a.opt_int("limit")?.unwrap_or(500).max(1) as usize;
        let r2 = |r: &[f64; 4]| r.map(|v| (v * 100.0).round() / 100.0);

        if Self::compare_mode(a)? == "nanodoc" {
            #[cfg(not(target_arch = "wasm32"))]
            {
                use nanopdf_engine::nanodoc::DiffCategory;
                let (nd, source) = self.run_nanodoc_compare(old, new, a)?;
                let side_json = |s: &nanopdf_engine::compare::ResolvedSide| {
                    let boxes = if !s.span_boxes.is_empty() {
                        &s.span_boxes
                    } else if !s.block_boxes.is_empty() {
                        &s.block_boxes
                    } else {
                        &s.anchor_boxes
                    };
                    json!({
                        "text": s.display_text,
                        "page": s.primary_page().map(|p| p + 1),
                        "rects": boxes.iter().map(|b| json!({ "page": b.page + 1, "rect": r2(&b.rect) })).collect::<Vec<_>>(),
                    })
                };
                let changes: Vec<Value> = nd
                    .items
                    .iter()
                    .take(limit)
                    .map(|item| {
                        json!({
                            "id": item.id.to_string(),
                            "kind": format!("{:?}", item.category).to_lowercase(),
                            "main_type": item.main_type,
                            "sub_type": item.sub_type,
                            "old": side_json(&item.left),
                            "new": side_json(&item.right),
                        })
                    })
                    .collect();
                return Ok(json!({
                    "mode": "nanodoc",
                    "result_source": source,
                    "identical": nd.identical(),
                    "total": nd.items.len(),
                    "replaced": nd.count_by_category(DiffCategory::Replace),
                    "inserted": nd.count_by_category(DiffCategory::Insert),
                    "deleted": nd.count_by_category(DiffCategory::Delete),
                    "faulty": nd.count_by_category(DiffCategory::Faulty),
                    "format": nd.count_by_category(DiffCategory::Format),
                    "changes": changes,
                }));
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = limit;
                return Err(failed("NanoDoc comparison is available only in the native client"));
            }
        }

        let c = self.session.compare(old, new).map_err(failed)?;
        let side =
            |s: &nanopdf_engine::compare::Side| json!({ "text": s.text, "page": s.page + 1, "rects": s.rects.iter().map(r2).collect::<Vec<_>>() });
        let list: Vec<Value> = c
            .changes
            .iter()
            .take(limit)
            .map(|ch| json!({ "kind": ch.kind.label().to_lowercase(), "old": side(&ch.old), "new": side(&ch.new) }))
            .collect();
        let visual: Vec<Value> = if a.opt_bool("visual")?.unwrap_or(false) {
            self.session.compare_visual(old, new, 72.0).map_err(failed)?.iter().map(|(p, r)| json!({ "page": p + 1, "rect": r2(r) })).collect()
        } else {
            Vec::new()
        };
        Ok(json!({
            "mode": "local",
            "visual": visual,
            "identical": c.identical(),
            "replaced": c.count(Kind::Replaced),
            "inserted": c.count(Kind::Inserted),
            "deleted": c.count(Kind::Deleted),
            "old_words": c.old_words,
            "new_words": c.new_words,
            "changes": list,
        }))
    }

    pub(crate) fn doc_compare_report(&mut self, a: &Args) -> Result<Value> {
        let (old, new) = self.compare_ids(a)?;
        let bytes = if Self::compare_mode(a)? == "nanodoc" {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let nd = self.nanodoc_comparison_for_use(old, new, a)?;
                self.session.compare_nanodoc_report(old, new, &nd, false).map_err(failed)?
            }
            #[cfg(target_arch = "wasm32")]
            {
                return Err(failed("NanoDoc comparison is available only in the native client"));
            }
        } else {
            self.session.compare_report(old, new).map_err(failed)?
        };
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        Ok(json!({ "path": path.to_string_lossy(), "bytes": bytes.len() }))
    }

    pub(crate) fn doc_compare_mark(&mut self, a: &Args) -> Result<Value> {
        let (old, new) = self.compare_ids(a)?;
        let n = if Self::compare_mode(a)? == "nanodoc" {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let nd = self.nanodoc_comparison_for_use(old, new, a)?;
                let n = self.session.mark_nanodoc_differences(new, &nd, false).map_err(failed)?;
                if let (Some(new_gen), Some(entry)) =
                    (self.session.get(new).map(|d| d.edit_generation()), self.nanodoc_comparisons.get_mut(&(old, new)))
                {
                    entry.new_generation = new_gen;
                }
                n
            }
            #[cfg(target_arch = "wasm32")]
            {
                return Err(failed("NanoDoc comparison is available only in the native client"));
            }
        } else {
            self.session.mark_differences(old, new).map_err(failed)?
        };
        Ok(json!({ "comments": n }))
    }
}

use super::*;

#[test]
fn all_embedded_catalogs_parse() {
    let cats = builtin_catalogs();
    assert_eq!(cats.len(), TRACK_CATALOG_JSONS.len() + ROAD_CATALOG_JSONS.len());
    assert!(cats.iter().all(|c| !c.entries.is_empty()));
}

#[test]
fn indexed_catalog_lookup_matches_linear_scan() {
    let cats = builtin_catalogs();
    for cat in &cats {
        for entry in &cat.entries {
            let linear = cats.iter().find_map(|c| c.entries.iter().find(|e| e.id == entry.id));
            let indexed = find_entry(&cats, &entry.id);
            assert_eq!(
                indexed.map(|e| (&e.id, &e.kind)),
                linear.map(|e| (&e.id, &e.kind)),
                "mismatch for catalog_id {}",
                entry.id
            );
        }
    }
    assert!(find_entry(&cats, "__missing_id__").is_none());
    // Subset slice fallback
    let single = &cats[0..1];
    let first_id = &cats[0].entries[0].id;
    assert_eq!(find_entry(single, first_id).map(|e| e.id.as_str()), Some(first_id.as_str()));
    // Three-rail detection: Maerklin C H0 (24188) vs Piko A H0 (55200)
    assert!(has_three_rail_catalog(&cats, "24188"));
    assert!(!has_three_rail_catalog(&cats, "55200"));
    assert!(!has_three_rail_catalog(&cats, "__missing__"));
    // Case-insensitive flex id fallback without allocation
    assert!(is_flex_id(&cats, "CUSTOM-FLEX-01"));
    assert!(!is_flex_id(&cats, "abc"));
}

#[test]
fn flex_snap_endpoint_aligns_tangent_bends_and_shortens() {
    let cats = builtin_catalogs();
    let entry = find_entry(&cats, "24900")
        .or_else(|| cats.iter().flat_map(|c| c.entries.iter()).find(|e| e.kind == "flex"))
        .expect("flex entry");
    let mut piece = create_piece(
        "flex-1".into(),
        entry,
        Transform { x: 0.0, y: 0.0, rotation: 0.0 },
        Some("layer-1".into()),
    );
    let orig_len = entry.length.unwrap_or(900.0);

    // Snap connector 1 to a track 450 mm ahead, 80 mm lateral offset, facing 150° (so flex exits at 330° / -30°)
    let ok = snap_flex_endpoint(&mut piece, &cats, 1, Vec2 { x: 450.0, y: 80.0 }, 150.0);
    assert!(ok, "flex endpoint should snap within range");
    assert!((piece.connectors[0].x - 0.0).abs() < 1e-6);
    assert!((piece.connectors[0].y - 0.0).abs() < 1e-6);
    assert!((piece.connectors[1].x - 450.0).abs() < 1e-6);
    assert!((piece.connectors[1].y - 80.0).abs() < 1e-6);
    // Exact 180° opposite of target connector angle (150° + 180° = 330°)
    assert!((piece.connectors[1].angle - 330.0).abs() < 1e-6);
    // Auto-shortened from ~900 mm down to curved arc length (~460-490 mm)
    let new_len = piece.custom_length.expect("custom_length set");
    assert!(new_len < orig_len && new_len > 450.0 && new_len < 520.0, "unexpected len {new_len}");
    assert!(piece.custom_offsets.is_none());

    // Now snap connector 0 while keeping connector 1 locked
    let ok0 = snap_flex_endpoint(&mut piece, &cats, 0, Vec2 { x: 50.0, y: -20.0 }, 10.0);
    assert!(ok0, "connector 0 should also snap while connector 1 stays anchored");
    assert!((piece.connectors[1].x - 450.0).abs() < 1e-6);
    assert!((piece.connectors[1].y - 80.0).abs() < 1e-6);
    assert!((piece.connectors[0].x - 50.0).abs() < 1e-6);
    assert!((piece.connectors[0].y - (-20.0)).abs() < 1e-6);
    assert!((piece.connectors[0].angle - 190.0).abs() < 1e-6);

    // Should expose all 5 handles (3 interior + c[1] + c[0])
    let handles = flex_bend_handles_world(&piece).expect("5 flex handles");
    assert!((handles[3].x - piece.connectors[1].x).abs() < 1e-6);
    assert!((handles[4].x - piece.connectors[0].x).abs() < 1e-6);

    // Over-length target beyond max flex length should be rejected
    assert!(!snap_flex_endpoint(&mut piece, &cats, 1, Vec2 { x: 5000.0, y: 0.0 }, 180.0));
}

#[test]
fn flex_endpoint_drag_both_ends_and_spline_preserves_locked_angles() {
    let cats = builtin_catalogs();
    let entry = cats
        .iter()
        .flat_map(|c| c.entries.iter())
        .find(|e| e.kind == "flex")
        .expect("flex entry");
    let mut piece = create_piece(
        "flex-2".into(),
        entry,
        Transform { x: 0.0, y: 0.0, rotation: 0.0 },
        Some("layer-1".into()),
    );

    // Free-drag c[1] to shorten to ~300 mm and bend
    apply_flex_endpoint_drag(&mut piece, &cats, 1, Vec2 { x: 280.0, y: 60.0 });
    let len1 = piece.custom_length.unwrap();
    assert!(len1 > 270.0 && len1 < 330.0, "expected shortened len, got {len1}");
    assert!((piece.connectors[0].x - 0.0).abs() < 1e-6);

    // Mark c[0] as connected and drag an interior bend handle -> c[0].angle must stay locked!
    let locked_a0 = piece.connectors[0].angle;
    piece.connectors[0].connected_to = Some(railbench_core::types::ConnectorRef {
        piece_id: "track-a".into(),
        connector_index: 1,
    });
    apply_flex_spline_offset(&mut piece, &cats, 1, Vec2 { x: 140.0, y: -40.0 });
    assert!((piece.connectors[0].angle - locked_a0).abs() < 1e-6);
    assert!(piece.custom_length.unwrap() > 250.0);
}

#[test]
fn flex_bend_cut_flip_reset_and_ramp_info() {
    let cats = builtin_catalogs();
    let entry = find_entry(&cats, "24094").expect("24094 flex");
    let mut flex = create_piece(
        "flx-a".into(),
        entry,
        Transform { x: 0.0, y: 0.0, rotation: 0.0 },
        None,
    );
    flex.elevation = Some(railbench_core::types::Elevation { start: 0.0, end: 18.0 });
    bend_flex_track(&mut flex, &cats, 600.0, Some(30.0));
    assert_eq!(flex.custom_radius, Some(600.0));
    let ri = get_flex_track_ramp_info(&flex, &cats);
    assert!(ri.is_ramp);
    assert!((ri.rise_mm - 18.0).abs() < 1e-6);

    let (first, second) = cut_flex_track(&flex, &cats, "flx-b".into()).expect("cut halves");
    assert_eq!(first.id, "flx-a");
    assert_eq!(second.id, "flx-b");
    assert!((first.elevation.unwrap().end - 9.0).abs() < 0.1);
    assert!((second.elevation.unwrap().start - 9.0).abs() < 0.1);

    let orig_end = (flex.connectors[1].x, flex.connectors[1].y);
    flip_flex_track_piece(&mut flex, &cats);
    assert!((flex.transform.x - orig_end.0).abs() < 0.2);
    assert!((flex.elevation.unwrap().start - 18.0).abs() < 0.1);

    reset_flex_track_to_original(&mut flex, &cats);
    assert!(flex.custom_radius.is_none());
    assert!(flex.custom_angle.is_none());
}

#[test]
fn all_builtin_catalog_entries_have_clean_english_translations() {
    let cats = builtin_catalogs();
    assert!(!cats.is_empty());

    let forbidden_words = [
        "Gleis",
        "Weiche",
        "Bogen",
        "Kreuzung",
        "Prellbock",
        "Anschluss",
        "Gerade",
        "Straße",
        "Strasse",
        "Schwellen",
        "Bettung",
        "Spur ",
    ];
    let forbidden_cats = [
        "Geraden",
        "Bögen",
        "Weichen",
        "Kreuzungen",
        "Anschluss",
        "Funktionsgleise",
        "Zubehör",
    ];

    let mut total_entries = 0usize;
    for cat in &cats {
        let cat_name_en = localized_catalog_name(cat, false);
        let cat_sys_en = localized_catalog_system(cat, false);
        for pat in [
            "Straßensystem",
            "Gleissystem",
            "Spur ",
            "Messinggleis",
            "Bettungsgleis",
            "Modellgleis",
            "-Gleis",
        ] {
            assert!(
                !cat_name_en.contains(pat),
                "catalog {} name_en still has {pat}: {cat_name_en}",
                cat.id
            );
            assert!(
                !cat_sys_en.contains(pat),
                "catalog {} sys_en still has {pat}: {cat_sys_en}",
                cat.id
            );
        }

        for entry in &cat.entries {
            total_entries += 1;
            let ne = entry
                .name_en
                .as_deref()
                .unwrap_or_else(|| panic!("missing name_en for {}/{}", cat.id, entry.id));
            assert!(
                !ne.trim().is_empty(),
                "empty name_en for {}/{}",
                cat.id,
                entry.id
            );
            let de = entry
                .description_en
                .as_deref()
                .unwrap_or_else(|| panic!("missing description_en for {}/{}", cat.id, entry.id));
            assert!(
                !de.trim().is_empty(),
                "empty description_en for {}/{}",
                cat.id,
                entry.id
            );

            for (field, val) in [("name_en", ne), ("description_en", de)] {
                assert!(
                    !val.chars().any(|c| "äöüÄÖÜß".contains(c)),
                    "German umlaut/eszett in {field} for {}/{}: {val}",
                    cat.id,
                    entry.id
                );
                for fw in forbidden_words {
                    assert!(
                        !val.contains(fw),
                        "German word {fw} in {field} for {}/{}: {val}",
                        cat.id,
                        entry.id
                    );
                }
            }

            let tr_cat = translate_catalog_category(&entry.category, false);
            for fc in forbidden_cats {
                assert_ne!(
                    tr_cat, fc,
                    "untranslated category for {}/{}: {tr_cat}",
                    cat.id, entry.id
                );
            }
        }
    }
    assert!(total_entries >= 800, "unexpected catalog count {total_entries}");
}

#[test]
fn all_builtin_models_and_key_actions_have_english_labels() {
    for m in crate::model_tools::BUILTIN_MODELS {
        assert!(!m.name_en.trim().is_empty(), "empty name_en for model {}", m.id);
        assert!(!m.desc_en.trim().is_empty(), "empty desc_en for model {}", m.id);
        let cat_en = localized_model_category(m.category, false);
        assert!(!cat_en.trim().is_empty());
    }
    for k in crate::settings::KEY_ACTION_DEFS {
        assert!(!k.label_en.trim().is_empty(), "empty label_en for key {}", k.id);
        assert!(!k.desc_en.trim().is_empty(), "empty desc_en for key {}", k.id);
    }
}

#[test]
fn tomix_finetrack_n_catalog_geometry_and_special_entries() {
    let cats = builtin_catalogs();
    let tomix = cats
        .iter()
        .find(|c| c.id == "tomix-finetrack-n")
        .expect("tomix-finetrack-n built-in catalog");
    assert_eq!(tomix.scale, "N");
    assert_eq!(tomix.gauge, Some(9.0));
    assert_eq!(tomix.has_roadbed, Some(true));
    assert_eq!(tomix.conductors, Some(2));
    assert!(tomix.entries.len() >= 50);

    // Mini Rail curves (C103, C140, C177) and Mini Turnouts (N-PR/PL140-30)
    let c140_30 = find_entry(&cats, "1112-30").expect("C140-30");
    assert_eq!(c140_30.radius, Some(140.0));
    assert_eq!(c140_30.angle, Some(30.0));
    let mini_pr = find_entry(&cats, "1231").expect("N-PR140-30");
    let mini_conns = local_connectors(mini_pr);
    assert_eq!(mini_conns.len(), 3);
    assert!((mini_conns[1].x - 70.0).abs() < 1e-6);
    assert!((mini_conns[2].x - 70.0).abs() < 1e-6);
    assert!((mini_conns[2].angle - 30.0).abs() < 1e-6);

    // Double crossover N-PX280 maintains exact 37 mm parallel track spacing
    let px280 = find_entry(&cats, "1247").expect("N-PX280");
    let px_conns = local_connectors(px280);
    assert_eq!(px_conns.len(), 4);
    assert!((px_conns[1].x - 280.0).abs() < 1e-6 && px_conns[1].y.abs() < 1e-6);
    assert!(px_conns[2].x.abs() < 1e-6 && (px_conns[2].y - 37.0).abs() < 1e-6);
    assert!((px_conns[3].x - 280.0).abs() < 1e-6 && (px_conns[3].y - 37.0).abs() < 1e-6);

    // Symmetrical Y-turnout N-PY280-15 branches +/-15 deg
    let py280 = find_entry(&cats, "1240").expect("N-PY280-15");
    let py_conns = local_connectors(py280);
    assert_eq!(py_conns.len(), 3);
    assert!((py_conns[1].y + py_conns[2].y).abs() < 1e-6);
    assert!((py_conns[1].angle - 345.0).abs() < 1e-6);
    assert!((py_conns[2].angle - 15.0).abs() < 1e-6);

    // TCS Electric Turntable II has 24 explicit 15 deg exits around R=106 mm
    let tt = find_entry(&cats, "1633").expect("1633 turntable");
    assert_eq!(tt.local_connectors.as_ref().map(|v| v.len()), Some(24));

    // Functional tracks & illuminated buffers
    assert!(is_feeder_entry(find_entry(&cats, "5534").expect("5534 feeder")));
    assert!(is_isolating_entry(find_entry(&cats, "1671").expect("1671 gap track")));
    assert!(is_uncoupler_entry(find_entry(&cats, "1521").expect("1521 uncoupler")));
    assert!(is_buffer_stop_entry(find_entry(&cats, "1421").expect("1421 buffer")));
    assert!(is_illuminated_buffer_entry(find_entry(&cats, "1422").expect("1422 LED buffer")));
    assert!(is_illuminated_buffer_entry(find_entry(&cats, "1423").expect("1423 LED buffer")));
}

#[test]
fn geometry_sort_orders_categories_and_places_specials_behind_normals() {
    let cats = builtin_catalogs();
    let tomix = cats
        .iter()
        .find(|c| c.id == "tomix-finetrack-n")
        .expect("tomix-finetrack-n");

    let mut entries: Vec<&CatalogEntry> = tomix.entries.iter().collect();
    entries.sort_by(|a, b| compare_catalog_entries_by_geometry(a, b));

    // Canonical category order: Geraden -> Bögen -> Weichen -> Kreuzungen -> Anschluss -> Funktionsgleise -> Zubehör
    let mut seen_ranks = Vec::new();
    for e in &entries {
        let r = canonical_category_rank(&e.category);
        if seen_ranks.last().copied() != Some(r) {
            seen_ranks.push(r);
        }
    }
    assert_eq!(seen_ranks, vec![0, 1, 2, 3, 4, 5, 6]);

    // Straights: normal fixed lengths ascending first, then special adapter/variable straights
    let straight_ids: Vec<&str> = entries
        .iter()
        .filter(|e| e.category == "Geraden")
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        straight_ids,
        vec![
            "1099-18.5",
            "1099-33",
            "1804",
            "1803",
            "1805",
            "1801",
            "1806",
            "1802",
            "1529",
            "1525",
        ]
    );
    assert!(!is_special_straight_entry(find_entry(&cats, "1802").unwrap()));
    assert!(is_special_straight_entry(find_entry(&cats, "1525").unwrap()));
    assert!(is_special_straight_entry(find_entry(&cats, "1529").unwrap()));

    // Curves: standard Fine Track radii (C243..C605) ascending before Mini/Super-Mini (C103..C177)
    let curve_ids: Vec<&str> = entries
        .iter()
        .filter(|e| e.category == "Bögen")
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        curve_ids,
        vec![
            "1863",
            "1855",
            "1854",
            "1851",
            "1197",
            "1852",
            "1864",
            "1856",
            "1865",
            "1858",
            "1199",
            "1853",
            "1870",
            "1111-30",
            "1111-60",
            "1112-30",
            "1112-60",
            "1113-30",
            "1113-60",
        ]
    );
    assert!(!is_special_curve_entry(find_entry(&cats, "1855").unwrap()));
    assert!(is_special_curve_entry(find_entry(&cats, "1112-60").unwrap()));

    // Turnouts: standard electric -> manual -> Mini -> Y -> 3-way -> curved, with L/R pairs adjacent
    let turnout_ids: Vec<&str> = entries
        .iter()
        .filter(|e| e.category == "Weichen")
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        turnout_ids,
        vec![
            "1271", "1272", "1273", "1274", "1225", "1226", "1231", "1232", "1240", "1261",
            "1262", "1278", "1279",
        ]
    );

    // Crossings: plain crossings -> double slips -> double crossover
    let crossing_ids: Vec<&str> = entries
        .iter()
        .filter(|e| e.category == "Kreuzungen")
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        crossing_ids,
        vec!["1322", "1323", "1321", "1324", "1245", "1246", "1247"]
    );

    // Cross-catalog checks: Kato Compact curves, Märklin K curved control track, Fleischmann flex/adjustable
    assert!(is_special_curve_entry(find_entry(&cats, "20-174").expect("Kato R150 Compact")));
    assert!(is_special_curve_entry(find_entry(&cats, "2299-B").expect("Maerklin K curved control")));
    assert!(is_special_straight_entry(find_entry(&cats, "9108").expect("Fleischmann adjustable")));
    assert!(is_special_straight_entry(find_entry(&cats, "9106").expect("Fleischmann flex")));
}

#[test]
fn tomix_catalog_uses_explicit_semantic_colors() {
    let cats = builtin_catalogs();
    let tomix = cats
        .iter()
        .find(|c| c.id == "tomix-finetrack-n")
        .expect("tomix-finetrack-n");

    for entry in &tomix.entries {
        let raw = entry
            .color
            .as_deref()
            .unwrap_or_else(|| panic!("missing explicit color on Tomix {}", entry.id));
        let parsed = crate::blueprint_colors::parse_hex_rgb(raw)
            .unwrap_or_else(|| panic!("invalid hex color {raw} on Tomix {}", entry.id));
        assert_eq!(
            crate::blueprint_colors::get_entry_blueprint_color(Some(entry), &entry.id).hex,
            parsed
        );
    }

    // L/R pairs share identical colors
    for (a, b) in [
        ("1271", "1272"),
        ("1225", "1226"),
        ("1273", "1274"),
        ("1231", "1232"),
        ("1261", "1262"),
        ("1278", "1279"),
        ("1322", "1323"),
        ("1245", "1246"),
    ] {
        assert_eq!(
            find_entry(&cats, a).unwrap().color,
            find_entry(&cats, b).unwrap().color,
            "L/R pair {a}/{b} should share identical color"
        );
    }

    // Angle variants of the same curve radius differ subtly (distinct hex, lighter shorter angle)
    for (wide, narrow) in [
        ("1855", "1863"),
        ("1851", "1854"),
        ("1852", "1197"),
        ("1856", "1864"),
        ("1858", "1865"),
        ("1853", "1199"),
        ("1111-60", "1111-30"),
        ("1112-60", "1112-30"),
        ("1113-60", "1113-30"),
    ] {
        let cw = crate::blueprint_colors::get_entry_blueprint_color(
            find_entry(&cats, wide),
            wide,
        );
        let cn = crate::blueprint_colors::get_entry_blueprint_color(
            find_entry(&cats, narrow),
            narrow,
        );
        assert_ne!(cw.hex, cn.hex, "angle variants {wide}/{narrow} should differ subtly");
        let lum = |c: crate::blueprint_colors::BlueprintColor| {
            let [r, g, b] = c.rgb_f32();
            0.299 * r + 0.587 * g + 0.114 * b
        };
        assert!(
            lum(cn) > lum(cw),
            "shorter angle {narrow} should be subtly lighter than {wide}"
        );
    }
}

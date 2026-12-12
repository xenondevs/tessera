use image::{Rgba, RgbaImage};
use std::path::Path;
use tessera::diagnostics::Diagnostics;
use tessera::resource::{ResourceId, cache::Caches, pack::ResourcePack, resource_manager::ResourceManager};
use tessera::scene::{Camera, FlatResolution, RenderError, RenderOptions, Renderer};

fn id(name: &'static str) -> ResourceId {
    ResourceId::from_static("test", name)
}

async fn renderer() -> Renderer {
    let pack = ResourcePack::new_dir("tests/pack").unwrap();
    let c = Caches::load(ResourceManager::new(vec![pack], Diagnostics::new())).await;
    let catalog = tessera::scene::catalog::Catalog::discover(&c.resources).await;
    catalog.prime_all(&c).await;
    assert!(c.diagnostics().is_empty(), "{:?}", c.diagnostics().snapshot());
    Renderer::new(c)
}

fn golden(name: &str, actual: &RgbaImage) {
    assert!(actual.pixels().any(|p| p[3] != 0), "{name} is blank");
    let path = Path::new("tests/golden").join(format!("{name}.png"));
    if std::env::var("UPDATE_GOLDENS").as_deref() == Ok("1") {
        assert!(std::env::var_os("CI").is_none());
        actual.save(path).unwrap();
        return;
    }
    let expected = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .into_rgba8();
    if expected == *actual {
        return;
    }
    let dir = Path::new("../target/render-diffs").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    expected.save(dir.join("expected.png")).unwrap();
    actual.save(dir.join("actual.png")).unwrap();
    assert_eq!(actual.dimensions(), expected.dimensions(), "{name}");
    let mut changed = 0;
    let diff = RgbaImage::from_fn(actual.width(), actual.height(), |x, y| {
        if actual[(x, y)] == expected[(x, y)] {
            Rgba([0, 0, 0, 0])
        } else {
            changed += 1;
            Rgba([255, 0, 255, 255])
        }
    });
    diff.save(dir.join("diff.png")).unwrap();
    panic!("{name}: {changed} pixels changed, see {}", dir.display());
}

#[tokio::test]
async fn model_views() {
    let r = renderer().await;
    let iso = RenderOptions::new(64).camera(Camera::ISOMETRIC);
    for (name, options) in [
        ("cube", iso),
        ("child", iso),
        ("thin", RenderOptions::dimensions(80, 48).fit(0.1)),
    ] {
        let image = r.render_model(&id(name), options).await.unwrap();
        golden(name, &image);
    }
}

#[tokio::test]
async fn variants() {
    let r = renderer().await;
    let options = RenderOptions::new(64);
    for (name, props) in [("off", "on=false"), ("on", "test:switch[ on=true ]")] {
        golden(name, &r.render_blockstate(&id("switch"), props, options).await.unwrap());
    }
    assert!(matches!(
        r.render_blockstate(&id("switch"), "on=other", options).await,
        Err(RenderError::NoVariant(..))
    ));
}

#[tokio::test]
async fn unprimed_resources() {
    let r = renderer().await;
    let opts = RenderOptions::new(32);
    assert!(matches!(
        r.render_blockstate(&id("unknown"), "", opts).await,
        Err(RenderError::NotPrimed(_))
    ));
    assert!(matches!(
        r.render_item(&id("unknown"), opts, FlatResolution::Native).await,
        Err(RenderError::NotPrimed(_))
    ));
}

#[tokio::test]
async fn flat_items() {
    let r = renderer().await;
    for name in ["flat", "layered"] {
        let opts = RenderOptions::dimensions(32, 16);
        let native = r.render_item(&id(name), opts, FlatResolution::Native).await.unwrap();
        assert_eq!(native.dimensions(), (2, 2));
        let expected = if name == "flat" {
            [0xff0000ff, 0x00ff00ff, 0x0000ffff, 0xffff00ff]
        } else {
            [0xff0000ff, 0x007f00ff, 0xffffffff, 0xffff00ff]
        };
        assert_eq!(
            native.as_raw(),
            &expected.into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>()
        );
        let scaled = r.render_item(&id(name), opts, FlatResolution::Requested).await.unwrap();
        assert_eq!(scaled.dimensions(), (32, 16));
        golden(name, &scaled);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_cold_and_warm_renders_agree() {
    let r = std::sync::Arc::new(renderer().await);
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let r = r.clone();
        tasks.spawn(async move { r.render_model(&id("thin"), RenderOptions::new(32)).await.unwrap() });
    }
    let images = tasks.join_all().await;
    let warm = r.render_model(&id("thin"), RenderOptions::new(32)).await.unwrap();
    assert!(images.iter().all(|image| *image == warm));
}

#[tokio::test]
async fn first_pack_wins_and_parent_can_come_from_lower_pack() {
    for (paths, expected) in [
        (["tests/override", "tests/pack"], "thin"),
        (["tests/pack", "tests/override"], "cube"),
    ] {
        let packs = paths.map(|p| ResourcePack::new_dir(p).unwrap());
        let r = Renderer::new(Caches::load(ResourceManager::new(packs.into(), Diagnostics::new())).await);
        let opts = RenderOptions::new(32);
        let actual = r.render_model(&id("alternate"), opts).await.unwrap();
        assert_eq!(actual, r.render_model(&id(expected), opts).await.unwrap());
        assert!(r.diagnostics().is_empty());
    }
}

#[tokio::test]
async fn broken_model_chains_report_the_requested_resource() {
    use tessera::diagnostics::Severity;
    let packs = ["tests/override", "tests/pack"].map(|p| ResourcePack::new_dir(p).unwrap());
    let c = Caches::load(ResourceManager::new(packs.into(), Diagnostics::new())).await;
    for (name, severity) in [("cycle", Severity::Warning), ("absent", Severity::Error)] {
        c.models.model(&c.resources, &id(name), c.diagnostics()).await;
        assert!(
            c.diagnostics()
                .drain()
                .iter()
                .any(|d| d.subject == id(name).to_string() && d.severity == severity)
        );
    }
}

#[tokio::test]
async fn vanilla_gui() {
    let r = renderer().await;
    for name in ["flat", "layered", "cube", "child", "thin", "uv", "steps"] {
        let options = RenderOptions::new(64);
        let flat = matches!(name, "flat" | "layered");
        let actual = if flat {
            r.render_item(&id(name), options, FlatResolution::Requested).await.unwrap()
        } else {
            r.render_model(&id(name), options).await.unwrap()
        };
        let expected = image::open(format!("tests/vanilla/{name}.png")).unwrap().into_rgba8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        let mut delta = [0; 4];
        let mut changed = 0;
        for (a, b) in actual.pixels().zip(expected.pixels()) {
            if a != b {
                changed += 1;
            }
            for c in 0..4 {
                delta[c] = delta[c].max(a[c].abs_diff(b[c]));
            }
        }
        // Vanilla Vulkan and Tessera round shaded faces one RGB level apart.
        let tolerance = if flat { 0 } else { 1 };
        assert!(
            delta[3] == 0 && delta[..3].iter().all(|&d| d <= tolerance),
            "{name}: {changed} differing pixels, max RGBA difference {delta:?}"
        );
    }
}

#[tokio::test]
async fn static_item_dispatch_includes_the_count_threshold() {
    let r = renderer().await;
    let render = async |name| {
        r.render_item(&id(name), RenderOptions::new(32), FlatResolution::Native)
            .await
            .unwrap()
    };
    // A single item has normalized count 1/64. After scaling, exactly the first entry matches.
    assert_eq!(render("dispatch").await, render("flat").await);
}

#[tokio::test]
async fn conditional_composite_matches_generated_layers() {
    let r = renderer().await;
    let opts = RenderOptions::dimensions(19, 31);
    let composite = r
        .render_item(&id("composite"), opts, FlatResolution::Requested)
        .await
        .unwrap();
    let layered = r
        .render_item(&id("layered"), opts, FlatResolution::Requested)
        .await
        .unwrap();
    assert_eq!(composite, layered);
    assert_eq!(
        tessera::encode::find_bounds(&composite),
        Some(tessera::encode::Bounds { min_x: 0, max_x: 18, min_y: 6, max_y: 24 })
    );
}

#[tokio::test]
async fn empty_item_is_distinct_from_an_unprimed_item() {
    let r = renderer().await;
    let result = r
        .render_item(&id("empty"), RenderOptions::new(32), FlatResolution::Requested)
        .await;
    assert!(matches!(result, Err(RenderError::NoGeometry(resource)) if resource == id("empty")));
}

#[tokio::test]
async fn locked_cube_keeps_world_aligned_texture_after_state_rotation() {
    let r = renderer().await;
    let render = async |props| {
        r.render_blockstate(&id("orientation"), props, RenderOptions::new(64))
            .await
            .unwrap()
    };
    let expected = render("rotation=none").await;
    for props in ["rotation=y", "rotation=x", "rotation=both"] {
        let actual = render(props).await;
        let changed = actual.pixels().zip(expected.pixels()).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 0, "{props}");
    }
}

//! Canvas 2D recording subset driven through real JavaScript: the
//! `width`/`height` reflected attributes (default 300×150),
//! `getContext('2d')` identity / non-`'2d'` `null`, `fillStyle`
//! serialization and invalid-value rejection, and the recorded
//! `fillRect`/`clearRect`/`save`/`restore` operations exposed through
//! the `Runtime::canvas_ops_for_test` test seam, plus raster replay of
//! the recording through `Runtime::canvas_rgba_for_test` (pixel-exact).

use gudea_dom::NodeId;
use gudea_javascript::Value;
use gudea_webapi::{CanvasOp, Runtime};

fn fixture() -> Runtime {
    let rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let body = doc.create_element("body");
        doc.append_child(html, body).unwrap();
        let canvas = doc.create_element("canvas");
        doc.set_attribute(canvas, "id", "c").unwrap();
        doc.append_child(body, canvas).unwrap();
        let plain = doc.create_element("div");
        doc.set_attribute(plain, "id", "plain").unwrap();
        doc.append_child(body, plain).unwrap();
    }
    rt
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn by_id(rt: &Runtime, id: &str) -> NodeId {
    let doc = rt.document();
    doc.walk(doc.root())
        .find(|&node| doc.attribute(node, "id") == Some(id))
        .unwrap_or_else(|| panic!("no element with id {id}"))
}

// ---------------------------------------------------------------------------
// width / height reflected attributes
// ---------------------------------------------------------------------------

#[test]
fn canvas_default_size_is_300_by_150() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "300");
    assert_eq!(debug(&mut rt, "document.getElementById('c').height"), "150");
}

#[test]
fn canvas_width_height_setters_reflect_and_persist() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 640; c.height = 480",
    );
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "640");
    assert_eq!(debug(&mut rt, "document.getElementById('c').height"), "480");
    // The setters write the content attributes (spec reflection), so the
    // host document sees them and setAttribute interoperates.
    let doc = rt.document();
    let id = by_id(&rt, "c");
    assert_eq!(doc.attribute(id, "width"), Some("640"));
    assert_eq!(doc.attribute(id, "height"), Some("480"));
    drop(doc);
    eval(
        &mut rt,
        "document.getElementById('c').setAttribute('width', '50')",
    );
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "50");
}

#[test]
fn canvas_dimension_setter_converts_like_webidl_unsigned_long() {
    let mut rt = fixture();
    // Fractional values truncate, negative values wrap modulo 2^32 before
    // the canvas maximum clamps them, and NaN becomes 0.
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 123.9",
    );
    assert_eq!(debug(&mut rt, "c.width"), "123");
    eval(&mut rt, "c.width = -1");
    assert_eq!(debug(&mut rt, "c.width"), "32767");
    eval(&mut rt, "c.width = NaN");
    assert_eq!(debug(&mut rt, "c.width"), "0");
}

#[test]
fn canvas_created_via_create_element_gets_the_same_members() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.createElement('canvas').width"),
        "300"
    );
    assert_eq!(
        debug(&mut rt, "document.createElement('canvas').height"),
        "150"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.createElement('CANVAS').getContext('2d') !== null"
        ),
        "true"
    );
}

// ---------------------------------------------------------------------------
// getContext
// ---------------------------------------------------------------------------

#[test]
fn canvas_getcontext_2d_is_stable_and_identical() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "var c = document.getElementById('c'); \
             c.getContext('2d') === c.getContext('2d')"
        ),
        "true"
    );
}

#[test]
fn canvas_getcontext_non_2d_modes_return_null() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext('webgl')"),
        "null"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('bitmaprenderer')"
        ),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext('2D')"),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext()"),
        "null"
    );
    // A failed mode lookup must not poison the later '2d' call.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('2d') !== null"
        ),
        "true"
    );
}

#[test]
fn non_canvas_elements_have_no_canvas_context_and_inert_dimensions() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').getContext('2d')"),
        "null"
    );
    // Documented divergence: width/height exist on every element here.
    // Reads return the defaults; writes are ignored rather than stored.
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').width"),
        "300"
    );
    eval(&mut rt, "document.getElementById('plain').width = 42");
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').width"),
        "300"
    );
    let doc = rt.document();
    assert_eq!(doc.attribute(by_id(&rt, "plain"), "width"), None);
}

#[test]
fn canvas_contexts_are_per_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var a = document.createElement('canvas'); \
         var b = document.createElement('canvas'); \
         a.getContext('2d').fillStyle = '#ff0000'",
    );
    assert_eq!(
        debug(&mut rt, "a.getContext('2d').fillStyle"),
        "\"#ff0000\""
    );
    assert_eq!(
        debug(&mut rt, "b.getContext('2d').fillStyle"),
        "\"#000000\""
    );
    assert_eq!(
        debug(&mut rt, "a.getContext('2d') === b.getContext('2d')"),
        "false"
    );
}

// ---------------------------------------------------------------------------
// fillStyle
// ---------------------------------------------------------------------------

#[test]
fn canvas_fillstyle_initial_value_is_black() {
    let mut rt = fixture();
    // HTML spec: the initial value of fillStyle is `#000000`.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('2d').fillStyle"
        ),
        "\"#000000\""
    );
}

#[test]
fn canvas_fillstyle_hex_serializes_to_lowercase_rrggbb() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#F00'",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#ff0000\"");
    eval(&mut rt, "ctx.fillStyle = '#00FF00'");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#00ff00\"");
    eval(&mut rt, "ctx.fillStyle = '  #123456  '");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#123456\"");
}

#[test]
fn canvas_fillstyle_named_and_functional_colors_are_kept_verbatim() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = 'red'",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"red\"");
    eval(&mut rt, "ctx.fillStyle = 'rgb(1, 2, 3)'");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"rgb(1, 2, 3)\"");
}

#[test]
fn canvas_fillstyle_invalid_values_are_ignored() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#123456'",
    );
    // Unparsable assignments are ignored (previous value kept), per spec.
    for bad in ["'not-a-color'", "'#12'", "'#gggggg'", "''", "'inherit'"] {
        eval(&mut rt, &format!("ctx.fillStyle = {bad}"));
        assert_eq!(
            debug(&mut rt, "ctx.fillStyle"),
            "\"#123456\"",
            "assignment {bad} must be ignored"
        );
    }
}

// ---------------------------------------------------------------------------
// Recorded operations (the canvas_ops_for_test seam)
// ---------------------------------------------------------------------------

#[test]
fn canvas_fillrect_records_args_and_fillstyle_at_call_time() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#ff0000'; ctx.fillRect(10, 20, 30, 40); \
         ctx.fillStyle = '#00ff00'; ctx.fillRect(1.5, 2.5, 3, 4)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 40.0,
                fill_style: "#ff0000".to_string(),
            },
            CanvasOp::FillRect {
                x: 1.5,
                y: 2.5,
                width: 3.0,
                height: 4.0,
                fill_style: "#00ff00".to_string(),
            },
        ]
    );
}

#[test]
fn canvas_clearrect_records_args() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.clearRect(5, 6, 7, 8)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::ClearRect {
            x: 5.0,
            y: 6.0,
            width: 7.0,
            height: 8.0,
        }]
    );
}

#[test]
fn canvas_missing_and_nan_rect_args_read_as_zero() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillRect(); ctx.clearRect(NaN, 1, 2, 3)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
                fill_style: "#000000".to_string(),
            },
            CanvasOp::ClearRect {
                x: 0.0,
                y: 1.0,
                width: 2.0,
                height: 3.0,
            },
        ]
    );
}

#[test]
fn canvas_save_restore_brackets_fillstyle_changes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#111111'; ctx.save(); \
         ctx.fillStyle = '#222222'; ctx.restore()",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#111111\"");
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::Save, CanvasOp::Restore]
    );
}

#[test]
fn canvas_restore_on_empty_stack_is_a_noop_and_nested_saves_unwind() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.restore(); \
         ctx.fillStyle = '#aaaaaa'; ctx.save(); \
         ctx.fillStyle = '#bbbbbb'; ctx.save(); \
         ctx.fillStyle = '#cccccc'; ctx.restore()",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#bbbbbb\"");
    eval(&mut rt, "ctx.restore()");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#aaaaaa\"");
    // One save is still on the stack; a third restore pops it, and the
    // fourth (empty stack) is a silent no-op.
    eval(&mut rt, "ctx.restore(); ctx.restore()");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#aaaaaa\"");
}

#[test]
fn canvas_ops_are_empty_without_a_context_or_for_non_canvas_nodes() {
    let mut rt = fixture();
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
    eval(&mut rt, "document.getElementById('c').getContext('webgl')");
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
    assert!(rt.canvas_ops_for_test(by_id(&rt, "plain")).is_empty());
    assert!(rt.canvas_ops_for_test(rt.document().root()).is_empty());
}

#[test]
fn canvas_ops_accumulate_across_isolated_runtimes_like_the_document() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillRect(1, 1, 1, 1)",
    );
    let mut isolated = rt.isolated_from();
    eval(
        &mut isolated,
        "var ctx2 = document.getElementById('c').getContext('2d'); \
         ctx2.clearRect(2, 2, 2, 2)",
    );
    // Same shared host state: the recording crosses the boundary (the
    // context JS object identity itself is only observable within one
    // runtime's script; script globals are per-runtime).
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 1.0,
                y: 1.0,
                width: 1.0,
                height: 1.0,
                fill_style: "#000000".to_string(),
            },
            CanvasOp::ClearRect {
                x: 2.0,
                y: 2.0,
                width: 2.0,
                height: 2.0,
            },
        ]
    );
}

// ---------------------------------------------------------------------------
// raster replay (canvas_rgba_for_test)
// ---------------------------------------------------------------------------

fn px(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

#[test]
fn raster_none_without_context_or_for_non_canvas() {
    let mut rt = fixture();
    // No getContext yet -> None (distinct from an empty recording).
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "c")).is_none());
    // Non-canvas element -> None even after touching getContext.
    eval(&mut rt, "document.getElementById('plain').getContext('2d')");
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "plain")).is_none());
}

#[test]
fn raster_fills_rect_with_default_black() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 3; \
         var ctx = c.getContext('2d'); ctx.fillRect(1, 1, 2, 1)",
    );
    let (w, h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!((w, h), (4, 3));
    assert_eq!(buf.len(), 4 * 3 * 4);
    assert_eq!(px(&buf, w, 1, 1), [0, 0, 0, 255]);
    assert_eq!(px(&buf, w, 2, 1), [0, 0, 0, 255]);
    assert_eq!(px(&buf, w, 0, 1), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 1, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 3, 1), [0, 0, 0, 0]);
}

#[test]
fn raster_respects_fill_style_and_src_over() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); \
         ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 2, 1); \
         ctx.fillStyle = 'rgba(0, 0, 255, 0.5)'; ctx.fillRect(0, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 1, 0), [255, 0, 0, 255]);
    // Alpha 0.5 quantizes to byte 128 first (sa=128/255), so src-over
    // gives r = 255*(1-128/255) = 127 and b = 255*(128/255) = 128.
    assert_eq!(px(&buf, w, 0, 0), [127, 0, 128, 255]);
}

#[test]
fn raster_named_and_rgb_functional_colors() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); \
         ctx.fillStyle = 'lime'; ctx.fillRect(0, 0, 1, 1); \
         ctx.fillStyle = 'rgb(10, 20, 30)'; ctx.fillRect(1, 0, 1, 1); \
         ctx.fillStyle = '#0f08'; ctx.fillRect(2, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&buf, w, 1, 0), [10, 20, 30, 255]);
    // #rgba expands nibbles: 0→0x00, f→0xff, 0→0x00, 8→0x88.
    assert_eq!(px(&buf, w, 2, 0), [0, 255, 0, 0x88]);
}

#[test]
fn raster_clear_rect_erases_and_negative_size_flips() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 2; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'red'; \
         ctx.fillRect(3, 0, -2, 1); ctx.clearRect(2, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    // fillRect(3,0,-2,1) covers x in [1,3): pixels 1 and 2.
    assert_eq!(px(&buf, w, 1, 0), [255, 0, 0, 255]);
    // clearRect(2,0,1,1) erased pixel 2 back to transparent.
    assert_eq!(px(&buf, w, 2, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 3, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_fractional_rect_uses_pixel_center_coverage() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'blue'; \
         ctx.fillRect(0.4, 0, 1.2, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    // Rect spans x in [0.4, 1.6): pixel centers 0.5, 1.5 inside; 2.5 outside.
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&buf, w, 1, 0), [0, 0, 255, 255]);
    assert_eq!(px(&buf, w, 2, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_hsl_fill_style_paints_nothing_documented() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 1; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'hsl(120, 100%, 50%)'; \
         ctx.fillRect(0, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_oversize_backing_store_is_refused() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 32767; c.height = 32767; \
         c.getContext('2d')",
    );
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "c")).is_none());
}

#[test]
fn ctx_canvas_back_reference_is_the_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "var c = document.getElementById('c'); c.getContext('2d').canvas === c"
        ),
        "true"
    );
}

#[test]
fn get_image_data_reads_raster_pixels() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#00ff00'; \
         ctx.fillRect(1, 0, 1, 1); \
         var d = ctx.getImageData(0, 0, 2, 1); \
         console.log(d.width + 'x' + d.height + ':' + d.data.length + ':' + \
                     d.data[0] + ',' + d.data[3] + ';' + d.data[4] + ',' + d.data[7])",
    );
    assert_eq!(rt.console(), vec!["2x1:8:0,0;0,255".to_string()]);
}

#[test]
fn get_image_data_out_of_bounds_is_transparent_and_negative_flips() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'blue'; \
         ctx.fillRect(0, 0, 2, 1); \
         var d = ctx.getImageData(1, 0, -2, 1); \
         console.log(d.width + ':' + d.data[2] + ',' + d.data[6]); \
         var e = ctx.getImageData(5, 5, 1, 1); \
         console.log(e.data[0] + ',' + e.data[3])",
    );
    // Negative width flips to x in [-1,1): first output pixel is the
    // out-of-canvas (-1) transparent pixel, second is canvas pixel 0.
    assert_eq!(rt.console(), vec!["2:0,255".to_string(), "0,0".to_string()]);
}

#[test]
fn get_image_data_zero_size_throws() {
    let mut rt = fixture();
    let err = rt.eval(
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.getImageData(0, 0, 0, 1)",
    );
    assert!(err.is_err(), "zero width must throw");
}

#[test]
fn to_data_url_round_trips_a_red_pixel_png() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 1; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#ff0000'; \
         ctx.fillRect(0, 0, 1, 1)",
    );
    let url = eval(&mut rt, "document.getElementById('c').toDataURL()")
        .to_js_string()
        .unwrap();
    let b64 = url
        .strip_prefix("data:image/png;base64,")
        .expect("png data url prefix");
    let png = gudea_network::websocket::base64_decode(b64).expect("valid base64");
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    // IHDR width/height are 1x1.
    assert_eq!(&png[12..16], b"IHDR");
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 1);
    assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 1);
    // The stored zlib stream ends the IDAT; a red 1x1 image's scanline is
    // filter byte 0 + (255,0,0,255) — present verbatim in stored blocks.
    assert!(
        png.windows(5).any(|w| w == [0u8, 255, 0, 0, 255]),
        "red pixel scanline must appear in the stored IDAT"
    );
}

#[test]
fn to_data_url_unknown_type_falls_back_to_png_and_non_canvas_throws() {
    let mut rt = fixture();
    let url = eval(
        &mut rt,
        "document.getElementById('c').toDataURL('image/jpeg')",
    )
    .to_js_string()
    .unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "got: {url}");
    let err = rt.eval("document.getElementById('plain').toDataURL()");
    assert!(err.is_err(), "non-canvas toDataURL must throw");
}

#[test]
fn canvas_context_methods_reject_a_foreign_this() {
    let mut rt = fixture();
    // Stashing a context method and calling it on a different receiver is
    // the observable "wrong this" case: it must throw, not record.
    let result = rt.eval(
        "var ctx = document.getElementById('c').getContext('2d'); \
         var f = ctx.fillRect; f.call({}, 1, 2, 3, 4)",
    );
    assert!(result.is_err(), "expected a TypeError for a foreign this");
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
}

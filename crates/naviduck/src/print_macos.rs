//! macOS native printing of paginated diagram PDFs via `NSPrintOperation` (70-models-er.md §11).

use std::cell::OnceCell;
use std::path::PathBuf;

use gpui_kit::{App, Window};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSPDFImageRep, NSPrintInfo, NSPrintOperation, NSView};
use objc2_foundation::{NSData, NSInteger, NSPoint, NSRange, NSRect, NSSize, NSUInteger};

struct PrintPdfIvars {
    rep: OnceCell<Retained<NSPDFImageRep>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "NaviduckPrintPdfView"]
    #[ivars = PrintPdfIvars]
    struct PrintPdfView;

    impl PrintPdfView {
        #[unsafe(method(knowsPageRange:))]
        fn knows_page_range(&self, range: *mut NSRange) -> Bool {
            let Some(rep) = self.ivars().rep.get() else {
                return Bool::NO;
            };
            let count = rep.pageCount().max(1) as NSUInteger;
            if !range.is_null() {
                unsafe {
                    (*range).location = 1;
                    (*range).length = count;
                }
            }
            Bool::YES
        }

        #[unsafe(method(rectForPage:))]
        fn rect_for_page(&self, page: NSInteger) -> NSRect {
            let Some(rep) = self.ivars().rep.get() else {
                return NSRect::new(NSPoint::ZERO, NSSize::ZERO);
            };
            let zero_based = (page - 1).clamp(0, (rep.pageCount() - 1).max(0));
            rep.setCurrentPage(zero_based);
            let bounds = rep.bounds();
            NSRect::new(NSPoint::ZERO, bounds.size)
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(rep) = self.ivars().rep.get() {
                let _ = rep.draw();
            }
        }
    }
);

impl PrintPdfView {
    fn new(mtm: MainThreadMarker, rep: Retained<NSPDFImageRep>) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::ZERO, rep.bounds().size);
        let this = PrintPdfView::alloc(mtm).set_ivars(PrintPdfIvars {
            rep: OnceCell::from(rep),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// Presents the macOS print panel for `pdf_path`. The caller owns cleanup of `pdf_path` after this
/// returns (whether printing succeeds, is canceled, or fails).
pub(crate) fn print_pdf_file(
    pdf_path: PathBuf,
    _window: &mut Window,
    _cx: &mut App,
) -> Result<(), String> {
    let bytes = std::fs::read(&pdf_path).map_err(|e| e.to_string())?;
    let Some(mtm) = MainThreadMarker::new() else {
        return Err("printing must run on the main thread".into());
    };
    let data = unsafe {
        NSData::initWithBytes_length(NSData::alloc(), bytes.as_ptr().cast(), bytes.len())
    };
    let rep = NSPDFImageRep::imageRepWithData(&data)
        .ok_or_else(|| "failed to load generated PDF for printing".to_string())?;
    let view = PrintPdfView::new(mtm, rep);
    let info = NSPrintInfo::sharedPrintInfo();
    let op = NSPrintOperation::printOperationWithView_printInfo(&view, &info);
    op.setShowsPrintPanel(true);
    op.setShowsProgressPanel(true);
    let _ran = op.runOperation();
    Ok(())
}

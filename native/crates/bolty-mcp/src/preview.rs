//! Shows pictures and PDFs to a client, with the system's own decoders. They're slow and block, so
//! call them off the async threads.

pub struct Picture {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

#[cfg(target_os = "macos")]
pub use mac::{pdf_text, picture};

#[cfg(target_os = "macos")]
mod mac {
    use objc2::AnyThread;
    use objc2::rc::autoreleasepool;
    use objc2_core_foundation::{
        CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFString, CFType,
    };
    use objc2_foundation::NSData;
    use objc2_image_io::{
        CGImageDestination, CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
        kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
    };
    use objc2_pdf_kit::PDFDocument;

    use super::Picture;

    /// Models shrink anything larger, so more would only cost time.
    const MAX_SIDE: i32 = 1568;

    /// Any picture macOS can open, HEIC and TIFF included, upright and small enough for a model.
    pub fn picture(bytes: &[u8]) -> Option<Picture> {
        // SAFETY: the options are the types ImageIO documents for these keys, and the data
        // outlives the calls that read it.
        unsafe {
            let source = CGImageSource::with_data(&CFData::from_bytes(bytes), None)?;
            let options = CFDictionary::<CFString, CFType>::from_slices(
                &[
                    kCGImageSourceCreateThumbnailFromImageAlways,
                    kCGImageSourceCreateThumbnailWithTransform,
                    kCGImageSourceThumbnailMaxPixelSize,
                ],
                &[
                    CFBoolean::new(true).as_ref(),
                    CFBoolean::new(true).as_ref(),
                    CFNumber::new_i32(MAX_SIDE).as_ref(),
                ],
            );
            let image = source.thumbnail_at_index(0, Some(options.as_opaque()))?;
            // These hold screenshots and drawings, maybe see-through; the rest are photos.
            let drawn = source.r#type().is_some_and(|t| {
                ["public.png", "com.compuserve.gif", "org.webmproject.webp"]
                    .contains(&t.to_string().as_str())
            });
            let (uti, mime) = if drawn {
                ("public.png", "image/png")
            } else {
                ("public.jpeg", "image/jpeg")
            };
            let out = CFMutableData::new(None, 0)?;
            let writer = CGImageDestination::with_data(&out, &CFString::from_str(uti), 1, None)?;
            writer.add_image(&image, None);
            writer.finalize().then(|| Picture {
                mime,
                bytes: out.to_vec(),
            })
        }
    }

    /// A PDF's text; empty for a scan. None when it can't be opened, as with a password.
    pub fn pdf_text(bytes: &[u8]) -> Option<String> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(bytes);
            // SAFETY: the document is made, used and dropped on this thread.
            unsafe {
                let document = PDFDocument::initWithData(PDFDocument::alloc(), &data)?;
                if document.isLocked() {
                    return None;
                }
                Some(document.string().map(|s| s.to_string()).unwrap_or_default())
            }
        })
    }
}

/// The app only runs on macOS; elsewhere this only has to build.
#[cfg(not(target_os = "macos"))]
pub fn picture(_: &[u8]) -> Option<Picture> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn pdf_text(_: &[u8]) -> Option<String> {
    None
}

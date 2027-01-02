// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A clip played from its address, without being kept: the system's own
//! player fetches what it needs and plays the sound, and hands over the
//! pictures to be drawn in the window.
//!
//! The FFmpeg the program brings cannot read `https`, and need not: on a
//! Mac there is AVFoundation. Elsewhere [`Stream::open`] says that there is
//! no such player, and the clip's page is opened instead.

/// How far a clip is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    /// Seconds into it.
    pub at: f64,
    /// How long it is; nought until that is known.
    pub length: f64,
    /// It waits for more to come.
    pub waiting: bool,
    /// It is not to be had: the address no longer holds, or there is no way
    /// to it.
    pub failed: bool,
}

/// A picture of a clip, four bytes to a pixel: red, green, blue, opacity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// Row by row from the top.
    pub pixels: Vec<u8>,
}

pub use player::Stream;

#[cfg(target_os = "macos")]
mod player {
    use std::ffi::c_void;

    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

    use super::{Moment, Picture};

    /// CoreMedia's time: `value` parts of which there are `scale` a second.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Time {
        value: i64,
        scale: i32,
        flags: u32,
        epoch: i64,
    }

    // SAFETY: laid out as CMTime is, field by field.
    unsafe impl Encode for Time {
        const ENCODING: Encoding = Encoding::Struct(
            "?",
            &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
        );
    }

    // SAFETY: a pointer to one is a pointer to a CMTime.
    unsafe impl RefEncode for Time {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
    }

    impl Time {
        fn seconds(self) -> f64 {
            // The first flag says that it is a time at all, the others that
            // it is endless or not known yet.
            if self.flags & 0b11101 == 1 && self.scale > 0 {
                self.value as f64 / f64::from(self.scale)
            } else {
                0.0
            }
        }

        fn at(seconds: f64) -> Time {
            Time {
                value: (seconds.max(0.0) * 600.0) as i64,
                scale: 600,
                flags: 1,
                epoch: 0,
            }
        }
    }

    /// CoreVideo's buffer, only ever seen from outside.
    #[repr(C)]
    struct Buffer([u8; 0]);

    // SAFETY: the name CoreVideo's own declaration gives it.
    unsafe impl RefEncode for Buffer {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
    }

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreVideo", kind = "framework")]
    unsafe extern "C" {
        static kCVPixelBufferPixelFormatTypeKey: *const NSString;
        fn CVPixelBufferLockBaseAddress(buffer: *mut Buffer, flags: u64) -> i32;
        fn CVPixelBufferUnlockBaseAddress(buffer: *mut Buffer, flags: u64) -> i32;
        fn CVPixelBufferGetBaseAddress(buffer: *mut Buffer) -> *const c_void;
        fn CVPixelBufferGetBytesPerRow(buffer: *mut Buffer) -> usize;
        fn CVPixelBufferGetWidth(buffer: *mut Buffer) -> usize;
        fn CVPixelBufferGetHeight(buffer: *mut Buffer) -> usize;
        fn CVPixelBufferRelease(buffer: *mut Buffer);
    }

    /// Four bytes a pixel, blue first: 'BGRA'.
    const BLUE_FIRST: u32 = 0x4247_5241;
    const READ_ONLY: u64 = 1;

    /// A clip being played. It stops when it is dropped.
    pub struct Stream {
        player: Retained<AnyObject>,
        item: Retained<AnyObject>,
        output: Retained<AnyObject>,
    }

    impl Stream {
        /// Gets the clip at `address` ready, paused.
        pub fn open(address: &str) -> Option<Stream> {
            let address = NSURL::URLWithString(&NSString::from_str(address))?;
            // SAFETY: AVFoundation's documented calls, with the types they
            // declare; the key is a constant string of CoreVideo's.
            unsafe {
                let item: Option<Retained<AnyObject>> =
                    msg_send![class!(AVPlayerItem), playerItemWithURL: &*address];
                let item = item?;
                let format = NSNumber::new_u32(BLUE_FIRST);
                let wanted =
                    NSDictionary::from_slices(&[&*kCVPixelBufferPixelFormatTypeKey], &[&*format]);
                let output: Allocated<AnyObject> =
                    msg_send![class!(AVPlayerItemVideoOutput), alloc];
                let output: Option<Retained<AnyObject>> =
                    msg_send![output, initWithPixelBufferAttributes: &*wanted];
                let output = output?;
                let _: () = msg_send![&*item, addOutput: &*output];
                let player: Allocated<AnyObject> = msg_send![class!(AVPlayer), alloc];
                let player: Option<Retained<AnyObject>> =
                    msg_send![player, initWithPlayerItem: &*item];
                Some(Stream {
                    player: player?,
                    item,
                    output,
                })
            }
        }

        /// Plays on.
        pub fn play(&self) {
            // SAFETY: a documented call without arguments.
            unsafe { msg_send![&*self.player, play] }
        }

        /// Stops where it is.
        pub fn pause(&self) {
            // SAFETY: a documented call without arguments.
            unsafe { msg_send![&*self.player, pause] }
        }

        /// Takes the sound away, or gives it back.
        pub fn mute(&self, muted: bool) {
            // SAFETY: a documented call with a truth value.
            unsafe { msg_send![&*self.player, setMuted: muted] }
        }

        /// Goes to `seconds`, to that very picture.
        pub fn seek(&self, seconds: f64) {
            let exactly = Time::at(0.0);
            // SAFETY: a documented call with three times.
            unsafe {
                msg_send![
                    &*self.player,
                    seekToTime: Time::at(seconds),
                    toleranceBefore: exactly,
                    toleranceAfter: exactly
                ]
            }
        }

        /// How far it is.
        pub fn moment(&self) -> Moment {
            // SAFETY: documented calls without arguments.
            unsafe {
                let at: Time = msg_send![&*self.player, currentTime];
                let length: Time = msg_send![&*self.item, duration];
                let status: isize = msg_send![&*self.item, status];
                let control: isize = msg_send![&*self.player, timeControlStatus];
                Moment {
                    at: at.seconds(),
                    length: length.seconds(),
                    waiting: control == 1 || status == 0,
                    failed: status == 2,
                }
            }
        }

        /// The picture to be shown now, when it is not the last one still.
        pub fn picture(&self) -> Option<Picture> {
            // SAFETY: the buffer is ours until it is released, and is read
            // only while it is locked, row by row within its bounds.
            unsafe {
                let at: Time = msg_send![&*self.player, currentTime];
                let new: bool = msg_send![&*self.output, hasNewPixelBufferForItemTime: at];
                if !new {
                    return None;
                }
                let nowhere: *mut Time = std::ptr::null_mut();
                let buffer: *mut Buffer = msg_send![
                    &*self.output,
                    copyPixelBufferForItemTime: at,
                    itemTimeForDisplay: nowhere
                ];
                if buffer.is_null() {
                    return None;
                }
                let mut picture = None;
                if CVPixelBufferLockBaseAddress(buffer, READ_ONLY) == 0 {
                    let (width, height) = (
                        CVPixelBufferGetWidth(buffer),
                        CVPixelBufferGetHeight(buffer),
                    );
                    let stride = CVPixelBufferGetBytesPerRow(buffer);
                    let from = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
                    if !from.is_null() && stride >= width * 4 && width * height > 0 {
                        let mut pixels = Vec::with_capacity(width * height * 4);
                        for row in 0..height {
                            let line =
                                std::slice::from_raw_parts(from.add(row * stride), width * 4);
                            for pixel in line.chunks_exact(4) {
                                pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
                            }
                        }
                        picture = Some(Picture {
                            width: width as u32,
                            height: height as u32,
                            pixels,
                        });
                    }
                    CVPixelBufferUnlockBaseAddress(buffer, READ_ONLY);
                }
                CVPixelBufferRelease(buffer);
                picture
            }
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            self.pause();
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod player {
    use super::{Moment, Picture};

    /// There is no such player here.
    pub enum Stream {}

    impl Stream {
        /// Nothing plays here.
        pub fn open(_: &str) -> Option<Stream> {
            None
        }

        /// Plays on.
        pub fn play(&self) {}

        /// Stops where it is.
        pub fn pause(&self) {}

        /// Takes the sound away, or gives it back.
        pub fn mute(&self, _: bool) {}

        /// Goes to a second.
        pub fn seek(&self, _: f64) {}

        /// How far it is.
        pub fn moment(&self) -> Moment {
            Moment::default()
        }

        /// The picture to be shown now.
        pub fn picture(&self) -> Option<Picture> {
            None
        }
    }
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Stream")
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// Plays three seconds of the clip at `CONCAT_TEST_STREAM`, silently.
    #[test]
    fn a_clip_plays_from_its_address() {
        let Ok(address) = std::env::var("CONCAT_TEST_STREAM") else {
            return;
        };
        let stream = Stream::open(&address).unwrap();
        stream.mute(true);
        stream.play();
        let begun = std::time::Instant::now();
        let mut pictures = 0;
        let mut first = None;
        let mut size = (0, 0);
        while begun.elapsed().as_secs_f64() < 8.0 && stream.moment().at < 3.0 {
            if let Some(picture) = stream.picture() {
                first.get_or_insert(begun.elapsed());
                pictures += 1;
                size = (picture.width, picture.height);
                assert_eq!(
                    picture.pixels.len(),
                    (picture.width * picture.height * 4) as usize
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        println!(
            "{pictures} pictures of {size:?}, the first after {first:?}, {:?}",
            stream.moment()
        );
        stream.seek(1.0);
        stream.pause();
        std::thread::sleep(std::time::Duration::from_millis(700));
        println!("then {:?}", stream.moment());
        assert!(pictures > 20);
    }
}

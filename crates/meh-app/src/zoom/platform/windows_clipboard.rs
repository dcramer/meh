use gpui_kit::{Image, ImageFormat};
use meh_app_web::web;
use std::{io::Cursor, prelude::v1::test};
use windows::{
    Win32::{
        Foundation::{GENERIC_ALL, HANDLE},
        Graphics::Gdi::{BITMAP, GetObjectW, HGDIOBJ},
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW,
            },
            Ole::{CF_BITMAP, CF_DIB},
            StationsAndDesktops::{
                CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW,
                SetProcessWindowStation, UOI_NAME,
            },
        },
    },
    core::{PCWSTR, w},
};

fn leave_the_users_clipboard_alone() {
    let mut name = [0_u16; 64];
    unsafe {
        let station = CreateWindowStationW(PCWSTR::null(), 0, GENERIC_ALL.0, None);
        SetProcessWindowStation(station.unwrap()).unwrap();
        let here = HANDLE(GetProcessWindowStation().unwrap().0);
        let into = Some(name.as_mut_ptr().cast());
        GetUserObjectInformationW(here, UOI_NAME, into, size_of_val(&name) as u32, None).unwrap();
    }
    let name = String::from_utf16_lossy(&name);
    let name = name.trim_end_matches('\0');
    assert!(
        !name.is_empty() && name != "WinSta0",
        "{name} is the user's"
    );
}

#[test]
#[ignore = "needs Windows: scripts/windows.sh --test"]
fn a_copied_image_can_be_pasted_in_programs_that_want_a_bitmap() {
    leave_the_users_clipboard_alone();
    let mut jpeg = Cursor::new(vec![]);
    let pixels = image::RgbImage::new(3, 2);
    pixels
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    web::copy_image(&Image::from_bytes(ImageFormat::Jpeg, jpeg.into_inner())).unwrap();
    unsafe {
        let (jfif, png) = (w!("JFIF"), w!("PNG"));
        let named = [jfif, png].map(|name| RegisterClipboardFormatW(name));
        for format in [named[0], named[1], CF_DIB.0.into()] {
            IsClipboardFormatAvailable(format).unwrap();
        }
        OpenClipboard(None).unwrap();
        let drawn = GetClipboardData(CF_BITMAP.0.into()).unwrap();
        let mut bitmap = BITMAP::default();
        let into = Some((&raw mut bitmap).cast());
        GetObjectW(HGDIOBJ(drawn.0), size_of::<BITMAP>() as i32, into);
        CloseClipboard().unwrap();
        assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (3, 2));
        let too_odd_to_convert = Image::from_bytes(ImageFormat::Png, b"png".to_vec());
        web::copy_image(&too_odd_to_convert).unwrap();
        IsClipboardFormatAvailable(named[1]).unwrap();
        assert!(IsClipboardFormatAvailable(CF_DIB.0.into()).is_err());
    }
}

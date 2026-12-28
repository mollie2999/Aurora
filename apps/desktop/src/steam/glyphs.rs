//! Filled glyphs of the Steam interface, drawn for Aurora: the Phosphor font
//! has outlines only. All are white on a square of 16 units and take the color
//! they are painted with.

use egui::{Color32, Rect, Ui};

/// The name of a glyph and its SVG.
pub type Glyph = (&'static str, &'static str);

macro_rules! glyph {
    ($name:ident, $body:literal) => {
        pub const $name: Glyph = (
            concat!("bytes://steam-", stringify!($name), ".svg"),
            concat!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><g fill="#fff" fill-rule="evenodd">"##, $body, "</g></svg>"),
        );
    };
}

glyph!(BACK, r##"<path d="M14.4 8H2.2M8 1.8 1.8 8 8 14.2" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>"##);
glyph!(FORWARD, r##"<path d="M1.6 8h12.2M8 1.8 14.2 8 8 14.2" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>"##);
glyph!(NEWS, r##"<path d="M1 6.1C1 4.7 1.9 3.9 3.3 3.9H6L12 1v12L6 10.1H3.3C1.9 10.1 1 9.3 1 7.9z"/><path d="M4 9.6h3.2V14H6c-1.3 0-2-.7-2-2z"/><path d="M13 4.6c1.9.6 1.9 4.2 0 4.8z"/>"##);
glyph!(BELL, r##"<path d="M8 1.6c-3 0-4.4 2.1-4.4 4.8v3L1.7 11.6v.9h12.6v-.9l-1.9-2.2v-3C12.4 3.7 11 1.6 8 1.6z"/><path d="M5.9 13.4h4.2c0 1-.9 1.5-2.1 1.5s-2.1-.5-2.1-1.5z"/>"##);
glyph!(SCREEN, r##"<path d="M1 2h14v9.6H1zM2.9 3.9v5.8h10.2V3.9z"/><path d="M4.4 11.4h7.2v1.4h-1V14H5.4v-1.2h-1z"/>"##);
glyph!(ADD, r##"<path d="M1 0h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H1a1 1 0 0 1-1-1V1a1 1 0 0 1 1-1zM6.8 4.2v2.6H4.2v2.4h2.6v2.6h2.4V9.2h2.6V6.8H9.2V4.2z"/>"##);
glyph!(DOWNLOAD, r##"<path d="M1 0h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H1a1 1 0 0 1-1-1V1a1 1 0 0 1 1-1zM7 2.4v3.4H4.4L8 9.2l3.6-3.4H9V2.4zM2.2 9.6v4h11.6v-4H12v2.2H4V9.6z"/>"##);
glyph!(FRIENDS, r##"<path d="M1 0h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H1a1 1 0 0 1-1-1V1a1 1 0 0 1 1-1zM3.7 5.5a1.7 1.7 0 1 0 3.4 0 1.7 1.7 0 1 0-3.4 0zM8.9 5.5a1.7 1.7 0 1 0 3.4 0 1.7 1.7 0 1 0-3.4 0zM3 12V9.9C3 8.7 3.8 8 5 8h.8c1.2 0 1.8.7 1.8 1.9V12zM8.4 12V9.9C8.4 8.7 9 8 10.2 8h.8c1.2 0 2 .7 2 1.9V12z"/>"##);
glyph!(LOCK, r##"<path d="M3.6 7.2h8.8c1 0 1.6.6 1.6 1.6v1.6c0 2.8-1.6 4.4-4.4 4.4H6.4C3.6 14.8 2 13.2 2 10.4V8.8c0-1 .6-1.6 1.6-1.6zM7.1 9.9v2.6h1.8V9.9z"/><path d="M5 7.6V5.4C5 3.7 6.2 2.6 8 2.6s3 1.1 3 2.8v2.2" fill="none" stroke="#fff" stroke-width="1.8"/>"##);
glyph!(DYNAMIC, r##"<path fill-opacity=".2" d="M1.75 1.75h12.5v12.5H1.75zM5.9 0 2.9 9.7h2.7L3.2 16.4 13.6 5h-2.8L12.8 0z"/><path d="M6.8.8h4.5L9.3 6.2h2.5L5 15.2l1.7-6.3H4.4z"/>"##);
glyph!(MINIMISE, r##"<path d="M1.5 8.4h13v1.1h-13z"/>"##);
glyph!(MAXIMISE, r##"<path d="M1 2h14v12H1zM2 4.7V13h12V4.7z"/>"##);
glyph!(RESTORE, r##"<path d="M1 5.4h9.8V14H1zM2 8v5h7.8V8z"/><path d="M4.4 2H15v8.6h-3.2v-1H14v-5H5.4v-.2h-1z"/>"##);
glyph!(COG, r##"<path d="M6.4 2.9L6.6 1.1L9.4 1.1L9.6 2.9L10.5 3.3L11.9 2.2L13.8 4.1L12.7 5.5L13.1 6.4L14.9 6.6L14.9 9.4L13.1 9.6L12.7 10.5L13.8 11.9L11.9 13.8L10.5 12.7L9.6 13.1L9.4 14.9L6.6 14.9L6.4 13.1L5.5 12.7L4.1 13.8L2.2 11.9L3.3 10.5L2.9 9.6L1.1 9.4L1.1 6.6L2.9 6.4L3.3 5.5L2.2 4.1L4.1 2.2L5.5 3.3zM8 5.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 1 0 0-4.4z"/>"##);
glyph!(ADD_ROUND, r##"<path d="M8 .4a7.6 7.6 0 1 0 0 15.2A7.6 7.6 0 1 0 8 .4zm0 .9a6.7 6.7 0 1 1 0 13.4A6.7 6.7 0 1 1 8 1.3z"/><path d="M7.5 3.8h1v3.7h3.7v1H8.5v3.7h-1V8.5H3.8v-1h3.7z"/>"##);
glyph!(READY, r##"<path d="M8 1.2a6.8 6.8 0 1 0 0 13.6A6.8 6.8 0 1 0 8 1.2zm0 1.7a5.1 5.1 0 1 1 0 10.2A5.1 5.1 0 1 1 8 2.9z"/><path d="M6.4 5v6l4.8-3z"/>"##);
glyph!(GRIP, r##"<path d="M0 3h16v2H0zM0 7h16v2H0zM0 11h16v2H0z"/>"##);
glyph!(UNFOLD, r##"<path d="m2.6 1.8 5.4 5 5.4-5M2.6 8.4l5.4 5 5.4-5" fill="none" stroke="#fff" stroke-width="1.6"/>"##);
glyph!(FOLD, r##"<path d="m2.6 7.6 5.4-5 5.4 5M2.6 14.2l5.4-5 5.4 5" fill="none" stroke="#fff" stroke-width="1.6"/>"##);
glyph!(PENCIL, r##"<path d="m10.9 1.6 3.5 3.5-8.8 8.8L1.2 15l1-4.5zM12 .7l.7-.6c.5-.4 1-.3 1.4.1l1.7 1.7c.4.4.5 1 .1 1.4l-.6.7z"/>"##);
glyph!(INSTALL, r##"<path d="M7 1h2v5.6h3L8 10.8 4 6.6h3z"/><path d="M.6 8.8h2.2v4h10.4v-4h2.2V15H.6z"/>"##);
glyph!(CLOSE, r##"<path d="m2.75 2.75 10.5 10.5m0-10.5-10.5 10.5" fill="none" stroke="#fff" stroke-width="1.5"/>"##);
glyph!(INFO, r##"<path d="M8 0a8 8 0 1 1 0 16A8 8 0 0 1 8 0zM6.6 2.9v2.4h2.8V2.9zM6 6.6v1.7h.7v3.1H5.8v1.7h4.4v-1.7h-.8V6.6z"/>"##);
glyph!(HEART, r##"<path d="M8 15 1.5 8.6C-.3 6.8-.2 4 1.4 2.4 3.1.8 5.8.9 7.4 2.6l.6.7.6-.7c1.6-1.7 4.3-1.8 6-.2 1.6 1.6 1.7 4.4-.1 6.2z"/>"##);
glyph!(TO_TOP, r##"<path d="M8 15V1.6M4.2 5.4 8 1.5l3.8 3.9" fill="none" stroke="#fff" stroke-width="1.6"/>"##);
glyph!(CLOUD, r##"<path d="M4 13.6a4 4 0 0 1-.7-7.9A5 5 0 0 1 12.8 6a3.8 3.8 0 0 1-.6 7.6z"/>"##);
glyph!(CLOUD_DONE, r##"<path d="M4 13.6a4 4 0 0 1-.7-7.9A5 5 0 0 1 12.8 6a3.8 3.8 0 0 1-.6 7.6zM11.4 6.6l-1.2-1.2-3 3.1-1.4-1.4-1.2 1.2 2.6 2.6z"/>"##);
glyph!(CLOUD_WRONG, r##"<path d="M4 13.6a4 4 0 0 1-.7-7.9A5 5 0 0 1 12.8 6a3.8 3.8 0 0 1-.6 7.6zM7.2 4.8v4.1h1.6V4.8zM7.2 9.8v1.6h1.6V9.8z"/>"##);
glyph!(CLOCK, r##"<path d="M8 .6a7.4 7.4 0 1 1 0 14.8A7.4 7.4 0 0 1 8 .6zM7 3.6v5.1l3.4 2.4 1-1.4-2.6-1.9V3.6z"/>"##);
glyph!(TROPHY, r##"<path d="M4 1h8v1.4h2.6v1.9c0 2-1.2 3.3-3.1 3.5-.5 1.2-1.4 2-2.6 2.3v1.9h2.4V15H4.7v-3h2.4v-1.9C5.9 9.8 5 9 4.5 7.8 2.6 7.6 1.4 6.3 1.4 4.3V2.4H4zM2.8 3.8v.5c0 1.1.5 1.8 1.3 2V3.8zM11.9 3.8v2.5c.8-.2 1.3-.9 1.3-2v-.5z"/>"##);
glyph!(TOOLS, r##"<path d="M5.6.6A4 4 0 0 1 6 5l8.7 8.3a1.3 1.3 0 0 1-1.9 1.9L4.6 6.5A4 4 0 0 1 .4 3.3L3 5l1.9-.8.3-1.9z"/><path d="M12.9.7 15.3 3.1 13.6 4.9 12.3 5 9.6 7.7 8.3 6.4 11 3.7 11.1 2.4zM6.9 7.8 8.2 9.1 4.3 14c-1.3 1.5-3.7-.9-2.3-2.3z"/>"##);
glyph!(PERSON, r##"<path d="M8 1a3 3 0 1 1 0 6.2A3 3 0 0 1 8 1zM2.6 15c0-3.9 1.9-6.3 5.4-6.3s5.4 2.4 5.4 6.3z"/>"##);
glyph!(PEOPLE, r##"<path d="M5 2.6a2.4 2.4 0 1 1 0 4.8 2.4 2.4 0 0 1 0-4.8zM11.6 4a2 2 0 1 1 0 4 2 2 0 0 1 0-4zM.6 14c0-3.5 1.5-5.6 4.4-5.6S9.4 10.5 9.4 14zM10.6 14c0-2-.4-3.6-1.2-4.7.6-.4 1.3-.6 2.2-.6 2.5 0 3.8 1.9 3.8 5.3z"/>"##);
glyph!(BURST, r##"<path d="m8 .4 1.5 2.9 3-1.5-.4 3.3 3.3.5L13.2 8l2.2 2.4-3.3.5.4 3.3-3-1.5L8 15.6l-1.5-2.9-3 1.5.4-3.3-3.3-.5L2.8 8 .6 5.6l3.3-.5-.4-3.3 3 1.5z"/>"##);
glyph!(PAD, r##"<path d="M4.3 3.2h7.4c1.5 0 2.3.9 2.7 2.5l1.2 4.9c.4 1.7-.3 2.7-1.5 2.7-.9 0-1.5-.5-2-1.3l-.9-1.4H4.8l-.9 1.4c-.5.8-1.1 1.3-2 1.3C.7 13.3 0 12.3.4 10.6l1.2-4.9C2 4.1 2.8 3.2 4.3 3.2zM4.5 5v1.2H3.3v1.2h1.2v1.2h1.2V7.4h1.2V6.2H5.7V5zM11.2 5a.9.9 0 1 0 0 1.8.9.9 0 0 0 0-1.8zM11.2 7.5a.9.9 0 1 0 0 1.8.9.9 0 0 0 0-1.8z"/>"##);
glyph!(HIDDEN, r##"<path d="M1 8c1.7-2.9 4-4.3 7-4.3S13.3 5.1 15 8c-1.7 2.9-4 4.3-7 4.3S2.7 10.9 1 8zM8 5.6a2.4 2.4 0 1 0 0 4.8 2.4 2.4 0 0 0 0-4.8z"/><path d="M2.6 13.4 13.4 2.6" stroke="#fff" stroke-width="1.8"/>"##);
glyph!(MORE, r##"<path d="M2.2 6.4a1.6 1.6 0 1 1 0 3.2 1.6 1.6 0 0 1 0-3.2zM8 6.4a1.6 1.6 0 1 1 0 3.2 1.6 1.6 0 0 1 0-3.2zM13.8 6.4a1.6 1.6 0 1 1 0 3.2 1.6 1.6 0 0 1 0-3.2z"/>"##);
glyph!(PENGUIN, r##"<path d="M8 0C5.6 0 4.6 1.8 4.6 4.2c0 2-3 4.4-3 7.6C1.6 14.6 4.2 16 8 16s6.4-1.4 6.4-4.2c0-3.2-3-5.6-3-7.6C11.4 1.8 10.4 0 8 0zM8 5.4c1.6 0 4.6 3 4.6 6.2 0 2-1.8 2.9-4.6 2.9s-4.6-.9-4.6-2.9C3.4 8.4 6.4 5.4 8 5.4z"/><path d="M3.4 7.4 1 11l1.6 1zM12.6 7.4 15 11l-1.6 1z"/>"##);
glyph!(PLAYER, r##"<path d="M4.7 4.3a3.3 3.3 0 1 0 6.6 0 3.3 3.3 0 1 0-6.6 0z"/><path d="M8 8.4c3.2 0 5.2 1.8 5.2 4.4 0 2-1.6 3-5.2 3s-5.2-1-5.2-3c0-2.6 2-4.4 5.2-4.4z"/>"##);
glyph!(TOOL, r##"<path d="M10.8 1.2a4 4 0 0 0-4.9 5l-4.5 4.5a2.2 2.2 0 1 0 3.1 3.1L9 9.3a4 4 0 0 0 5-4.9l-2.4 2.3-2.2-.6-.6-2.2z"/>"##);
glyph!(DONE, r##"<path d="M1.6 8.4 6 12.8 14.6 3.6" fill="none" stroke="#fff" stroke-width="2.4"/>"##);
glyph!(STAR_LINE, r##"<path d="m8 1.600 1.900 4.300 4.700.500-3.500 3.100 1 4.600L8 11.700l-4.100 2.400 1-4.600L1.400 6.400l4.700-.500z" fill="none" stroke="#fff" stroke-width="1.100"/>"##);
glyph!(STAR, r##"<path d="m8 1 2.1 4.7 5.1.5-3.8 3.4 1.1 5L8 12l-4.5 2.6 1.1-5L.8 6.2l5.1-.5z"/>"##);
glyph!(PUZZLE, r##"<path d="M1 5.2h3.6C3.6 3.4 4.6 1.6 6.4 1.6s2.8 1.8 1.8 3.6h3.4v3.4c1.8-1 3.6 0 3.6 1.8s-1.8 2.8-3.6 1.8V15H8.6c.8-1.6 0-2.8-1.6-2.8S4.6 13.4 5.4 15H1z"/>"##);
glyph!(SPHERE, r##"<path fill-rule="evenodd" d="M8 1a7 7 0 1 1 0 14A7 7 0 0 1 8 1zM5.8 3.4a2.2 2.2 0 1 0 0 4.4 2.2 2.2 0 0 0 0-4.4z"/>"##);
glyph!(RETRY, r##"<path d="M12.9 5.2A5.9 5.9 0 1 0 13.9 9" fill="none" stroke="#fff" stroke-width="2"/><path d="M14.6 1.2v5.4H9.2z"/>"##);
glyph!(PAPER, r##"<path d="M2.6 1h7.6l3.2 3.2V15H2.6zM4.6 5v1.4h6.8V5zM4.6 7.8v1.4h6.8V7.8zM4.6 10.6V12h4.6v-1.4z"/>"##);
glyph!(ALERT, r##"<path d="M8 1l7.5 13.5H.5zM7.1 6v4.4h1.8V6zM7.1 11.5v1.7h1.8v-1.7z"/>"##);
glyph!(RELOAD, r##"<path d="M13.2 8.9A5.3 5.3 0 1 1 11.6 4" fill="none" stroke="#fff" stroke-width="1.9" stroke-linecap="round"/><path d="M9.2 5.5h5.3V.2z"/>"##);
glyph!(RELOAD_PAGE, r##"<path d="M8 3C5.2 3.100 3.500 5 3.500 8.400M8 13c2.800-.1 4.500-2 4.500-5.400" fill="none" stroke="#fff" stroke-width="2"/><path d="M.3 8h6.4L3.500 12zM9.300 8h6.400L12.500 4z"/>"##);
glyph!(PHONE, r##"<path d="M4.6.6h6.8c.8 0 1.4.6 1.4 1.4v12c0 .8-.6 1.4-1.4 1.4H4.6c-.8 0-1.4-.6-1.4-1.4V2c0-.8.6-1.4 1.4-1.4zM4.7 2.6v9.2h6.6V2.6zM8 12.7a.8.8 0 1 0 0 1.6.8.8 0 0 0 0-1.6z"/><path d="m6 7.2 1.5 1.5L10.2 5.6" fill="none" stroke="#fff" stroke-width="1"/>"##);
glyph!(MAIL, r##"<path d="M.6 3.4 8 8.9l7.4-5.5v9.2H.6z"/><path d="M1.2 2.6h13.6L8 7.6z"/>"##);

// The kinds of notifications.
glyph!(COMMENT, r##"<path d="M1.4 1.6h9.2v6.6H5.8L3.4 10.6V8.2h-2z"/><path d="M11.8 4.6h2.8v6.6h-1.4v2.6l-2.8-2.6H5.6l1.8-1.8h4.4z"/>"##);
glyph!(MESSAGE, r##"<path d="M1 2h14v9.4H7.4L3.8 14.8v-3.4H1z"/>"##);
glyph!(TAG, r##"<path d="M1 1h6.6l7.6 7.6-6.6 6.6L1 7.6zM4.2 2.8a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8z"/>"##);
glyph!(LAYERS, r##"<path d="M8 .8 15.4 4.6 8 8.4.6 4.6z"/><path d="M2.6 6.7 8 9.5l5.4-2.8 2 1.1L8 11.6.6 7.8z"/><path d="M2.6 9.9 8 12.7l5.4-2.8 2 1.1L8 14.8.6 11z"/>"##);
glyph!(GIFT, r##"<path d="M.8 5h6.4v3H.8zM8.8 5h6.4v3H8.8zM1.8 9h5.4v6H1.8zM8.8 9h5.4v6H8.8z"/><path d="M7.8 4.6C5 4.6 3 4 3 2.6 3 1.4 4 .9 5 1.2c1.300.4 2.300 1.8 2.800 3.4zM8.200 4.600c2.800 0 4.800-.6 4.800-2 0-1.200-1-1.700-2-1.400-1.300.4-2.300 1.800-2.800 3.400z"/>"##);
glyph!(SWAP, r##"<path d="M10 1.400 15 5l-5 3.600V6.200H1.400V3.800H10zM6 7.400v2.400h8.600v2.400H6v2.400L1 11z"/>"##);

// On the pages of the web.
glyph!(LINES, r##"<path d="M1 2h14v2.6H1zM1 6.7h14v2.6H1zM1 11.4h14V14H1z"/>"##);
glyph!(THUMB, r##"<path d="M.8 6.8h3v7.6h-3zM4.9 7l2.9-3.6L8.3.8c1.6-.4 2.6.7 2.4 2.4L10.2 6h3.6c1.1 0 1.6.9 1.3 1.8l-1.8 5.3c-.3.9-.9 1.3-1.8 1.3H7.1l-2.2-1z"/>"##);
glyph!(THUMB_DOWN, r##"<path d="M15.2 9.2h-3V1.6h3zM11.1 9l-2.9 3.6-.5 2.6c-1.6.4-2.6-.7-2.4-2.4L5.8 10H2.2C1.1 10 .6 9.1.9 8.2l1.8-5.3c.3-.9.9-1.3 1.8-1.3h4.4l2.2 1z"/>"##);
glyph!(QUOTE, r##"<path d="M1 8.6C1 5 3 2.800 6.600 2.400v2.200C5 5 4.100 5.900 4 7.200h2.600v5.600H1zM9 8.600c0-3.600 2-5.800 5.600-6.200v2.200c-1.600.4-2.500 1.300-2.600 2.600h2.600v5.600H9z"/>"##);
glyph!(BUBBLES, r##"<path d="M.8 1.800h8.400v6H5.200L3 10V7.800H.8z"/><path d="M10.600 5h4.600v6.600h-1.400v2.600l-2.600-2.600H6.600V9.200h4z"/>"##);
glyph!(ENVELOPE, r##"<path d="M0 3.6 8 9l8-5.4v9.6H0z"/><path d="M.6 2.6h14.8L8 7.6z"/>"##);
glyph!(PIN, r##"<path d="M4 1h8v1.6h-1.2l.6 4.2c1.3.5 2 1.3 2 2.6H9L8 15l-1-5.6H2.6c0-1.3.7-2.1 2-2.6l.6-4.2H4z"/>"##);
// The pin as it stands on a card: put in from the right.
glyph!(PIN_ASLANT, r##"<g transform="rotate(45 8 8)"><path d="M4 1h8v1.6h-1.2l.6 4.2c1.3.5 2 1.3 2 2.6H9L8 15l-1-5.6H2.6c0-1.3.7-2.1 2-2.6l.6-4.2H4z"/></g>"##);
glyph!(RIBBON, r##"<path d="M8 .4a4.8 4.8 0 1 1 0 9.6A4.8 4.8 0 0 1 8 .4zm0 2.1a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4z"/><path d="M5 9.8c.9.7 1.9 1 3 1s2.1-.3 3-1V16l-3-2-3 2z"/>"##);
glyph!(FLAG, r##"<path d="M1.6 1.6H3V15H1.6zM4 2.6c1.8-1 3.4-.8 4.8 0s3 .8 5.4 0v6.6c-2.4.8-4 .8-5.4 0S5.8 8.200 4 9.200z"/>"##);
glyph!(BUBBLE, r##"<path d="M2.4 1.6h11.2c1 0 1.6.6 1.6 1.6v6.2c0 1-.6 1.6-1.6 1.6H8.6L4.4 14.8V11h-2C1.4 11 .8 10.4.8 9.4V3.2c0-1 .6-1.6 1.6-1.6z"/>"##);
glyph!(WATCH, r##"<path d="M3 2.600h10c1.700 0 2.600.9 2.600 2.600v5.600c0 1.700-.9 2.600-2.600 2.600H3c-1.700 0-2.600-.9-2.600-2.600V5.200c0-1.700.9-2.600 2.600-2.600zM6.400 5.200v5.600L11 8z"/>"##);
glyph!(LENS, r##"<path d="M4.400 1h7.200C13.800 1 15 2.200 15 4.400v7.200c0 2.200-1.200 3.400-3.400 3.400H4.400C2.200 15 1 13.800 1 11.600V4.400C1 2.200 2.200 1 4.400 1zm.2 1.500c-1.400 0-2.100.7-2.100 2.100v6.800c0 1.400.7 2.100 2.100 2.100h6.800c1.400 0 2.100-.7 2.100-2.100V4.600c0-1.400-.7-2.100-2.100-2.100zM8 4.600a3.400 3.400 0 1 1 0 6.800 3.400 3.400 0 0 1 0-6.800zm0 1.500a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z"/>"##);
glyph!(NOTE, r##"<path d="M4.4 2.4 15.2.4v10.9h-1.7V4L6.1 5.4v8H4.4z"/><path d="M.8 13.2a2.65 2.4 0 1 0 5.3 0 2.65 2.4 0 1 0-5.3 0zM9.9 11.2a2.65 2.4 0 1 0 5.3 0 2.65 2.4 0 1 0-5.3 0z"/>"##);
glyph!(SEARCH, r##"<path d="M6.6 1.4a5.2 5.2 0 1 1 0 10.4 5.2 5.2 0 0 1 0-10.4z" fill="none" stroke="#fff" stroke-width="2.4"/><path d="m10.4 10.4 4.4 4.4" fill="none" stroke="#fff" stroke-width="2.8"/>"##);
glyph!(CALENDAR, r##"<path d="M3.4.8h1.8v1.6h5.6V.8h1.8v1.6h2.2v12.8H1.2V2.4h2.2zM2.7 6v7.7h10.6V6z"/><path d="M4 7.2h1.8v1.6H4zM7.1 7.2h1.8v1.6H7.1zM10.2 7.2H12v1.6h-1.8zM4 10.6h1.8v1.6H4zM7.1 10.6h1.8v1.6H7.1z"/>"##);
glyph!(HANDHELD, r##"<path d="M1.6 4h12.8c.9 0 1.4.5 1.4 1.4v5.2c0 .9-.5 1.4-1.4 1.4H1.6C.7 12 .2 11.5.2 10.6V5.4C.2 4.5.7 4 1.6 4zM3.9 5.2v5.6h8.2V5.2zM1.4 6.2v1.4h1.4V6.2zM13.2 6.2v1.4h1.4V6.2z"/>"##);
glyph!(CARDS, r##"<path d="M1.4 2.6h8.4v10.8H1.4zM3 4.2v7.6h5.2V4.2z"/><path d="M10.8 3.4l3.8 1-2.5 9.4-1.3-.3z"/>"##);
glyph!(CAST, r##"<path d="M1 2.4h14v11.2H9.4v-2h3.6V4.4H3v2.2H1z"/><path d="M1 11.6a2 2 0 0 1 2 2H1zM1 8.2a5.4 5.4 0 0 1 5.4 5.4H5A4 4 0 0 0 1 9.6z"/>"##);
glyph!(HEADSET, r##"<path d="M3.2 3.8h9.6c1 0 1.6.5 1.7 1.4h.7c.4 0 .6.3.6.6v2.6c0 .4-.2.6-.6.6h-.7c-.3 2-1.3 3.2-3 3.2-1.4 0-2-1.6-3.5-1.6s-2.1 1.6-3.5 1.6c-1.7 0-2.7-1.2-3-3.2H.8c-.4 0-.6-.2-.6-.6V5.8c0-.3.2-.6.6-.6h.7c.1-.9.7-1.4 1.7-1.4z"/>"##);
// In the window of the screenshots.
glyph!(GRID_9, r##"<path d="M.4.4h4.3v4.3H.4zM5.9.4h4.3v4.3H5.9zM11.4.4h4.3v4.3h-4.3zM.4 5.9h4.3v4.3H.4zM5.9 5.9h4.3v4.3H5.9zM11.4 5.9h4.3v4.3h-4.3zM.4 11.4h4.3v4.3H.4zM5.9 11.4h4.3v4.3H5.9zM11.4 11.4h4.3v4.3h-4.3z"/>"##);
glyph!(UPLOAD, r##"<path d="m8 .9 4.6 4.6-1.4 1.4L9 4.7v5.7H7V4.7L4.8 6.9 3.4 5.5z"/><path d="M.6 10.6h2.3v2.2h10.2v-2.2h2.3V15H.6z"/>"##);
glyph!(BIN, r##"<path d="M5.9.9h4.2l1 1.9h3.3v1.9H1.6V2.8h3.3zM2.9 6.2h10.2l-.9 8.9H3.8z"/>"##);
glyph!(EYE, r##"<path d="M1 8c1.7-2.9 4-4.3 7-4.3S13.3 5.1 15 8c-1.7 2.9-4 4.3-7 4.3S2.7 10.9 1 8zM8 5.3a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4z"/>"##);
glyph!(COPY, r##"<path d="M1.4 4.6h2.8v8h6.4v2.6H1.4z"/><path d="M5.6.8h6l3 3v7.4h-9zM7 2.6V4h3.6V2.6zM7 5.4v1.4h5.8V5.4zM7 8.2v1.4h5.8V8.2z"/>"##);
glyph!(NO_PICTURE, r##"<path d="M1 2.4h14v5l-2.6 2-2.5-2.2-3 2.4-2.3-2L1 9.8zM4.7 3.9a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6z"/><path d="m1 11.8 3.5-2.2 2.4 2 3-2.4 2.5 2.2 2.6-1.9v4.1H1z"/>"##);
glyph!(LEFT, r##"<path d="M10.9 1.6 4.5 8l6.4 6.4" fill="none" stroke="#fff" stroke-width="2.3"/>"##);
glyph!(RIGHT, r##"<path d="M5.1 1.6 11.5 8l-6.4 6.4" fill="none" stroke="#fff" stroke-width="2.3"/>"##);

// The list of the settings window.
glyph!(ACCOUNT, r##"<path d="M.8 2.4h14.4v11.2H.8zM3.6 6a1.8 1.8 0 1 0 3.6 0 1.8 1.8 0 1 0-3.6 0zM2.4 12v-.8c0-1.6 1.2-2.6 3-2.6s3 1 3 2.6v.8zM9.4 4.8v1.3h4V4.8zM9.4 7.6v1.3h4V7.6z"/>"##);
glyph!(CONTACTS, r##"<circle cx="4.6" cy="5.2" r="2.1"/><path d="M.8 13.8v-2.6c0-2 1.4-3 3.8-3s3.8 1 3.8 3v2.6z"/><circle cx="11.7" cy="4" r="2.1"/><path d="M9.8 12.9v-1.8c0-1.3-.4-2.2-1.1-2.9.7-.7 1.7-1 3-1 2.4 0 3.6 1 3.6 3v2.7z"/>"##);
glyph!(FAMILY, r##"<circle cx="3.9" cy="3.4" r="2"/><circle cx="12.1" cy="3.4" r="2"/><circle cx="8" cy="8" r="1.8"/><path d="M4.6 14.6v-1.3c0-1.7 1.2-2.6 3.4-2.6s3.4.9 3.4 2.6v1.3z"/><path d="M.8 13.4V9.4c0-2.2 1.1-3.2 3-3.2.9 0 1.6.2 2.1.6-.7.9-.8 2.1-.4 3.1-1.1.6-1.7 1.6-1.8 3.5zM15.2 13.4V9.4c0-2.2-1.1-3.2-3-3.2-.9 0-1.6.2-2.1.6.7.9.8 2.1.4 3.1 1.1.6 1.7 1.6 1.8 3.5z"/>"##);
// The grown-up in front, or the child.
glyph!(ADULT, r##"<circle cx="5.2" cy="3" r="2.4"/><path d="M1 15v-4.4c0-2.7 1.4-4 4.2-4s4.2 1.3 4.2 4V15z"/><g opacity=".35"><circle cx="12.3" cy="7.4" r="1.8"/><path d="M10.4 15v-3c0-1.4.5-2 1.9-2s2.3.7 2.3 2.2V15z"/></g>"##);
glyph!(CHILD, r##"<g opacity=".35"><circle cx="5.2" cy="3" r="2.4"/><path d="M1 15v-4.4c0-2.7 1.4-4 4.2-4s4.2 1.3 4.2 4V15z"/></g><circle cx="12.3" cy="7.4" r="1.8"/><path d="M10.4 15v-3c0-1.4.5-2 1.9-2s2.3.7 2.3 2.2V15z"/>"##);
glyph!(SHIELD, r##"<path d="M8 .8c1.9 1.3 4.1 2 6.6 2.2v4.6c0 3.6-2.6 6.3-6.6 7.7C4 13.9 1.4 11.2 1.4 7.6V3C3.9 2.8 6.1 2.1 8 .8z"/>"##);
glyph!(NOTICE, r##"<path d="M1.2 8a6.8 6.8 0 1 0 13.6 0A6.8 6.8 0 1 0 1.2 8zM6.7 3.6h2.6L8.9 9H7.1zM6.8 10.3h2.4v2.2H6.8z"/>"##);
glyph!(CART, r##"<path d="M.8 2h2.7l.8 2h10.9l-2 6.4H5.3L2.5 3.5H.8z"/><circle cx="6.5" cy="12.8" r="1.2"/><circle cx="12" cy="12.8" r="1.2"/>"##);
glyph!(GRID, r##"<path d="M1.6 1.6h5.8v5.8H1.6zM8.6 1.6h5.8v5.8H8.6zM1.6 8.6h5.8v5.8H1.6zM8.6 8.6h5.8v5.8H8.6z"/>"##);
glyph!(SAVE, r##"<path d="M.8 10h1.9v2.7h10.6V10h1.9v4.5H.8z"/><path d="M7 1h2v5l1.9-1.8 1.3 1.4L8 9.7 3.8 5.6l1.3-1.4L7 6z"/>"##);
glyph!(DRIVE, r##"<path d="M3.3 2h9.4l2 6.6H1.3z"/><path d="M.8 9.8h14.4V14H.8zM9.4 11.1v1.6H11v-1.6zM12.2 11.1v1.6h1.6v-1.6z"/>"##);
glyph!(CLOUD_SYNC, r##"<path d="M4.4 14.2C2.2 14.2.8 12.7.8 10.8c0-1.6 1-2.9 2.5-3.3C3.4 4.4 5.3 1.8 8 1.8s4.6 2.6 4.7 5.7c1.5.4 2.5 1.7 2.5 3.3 0 1.9-1.4 3.4-3.6 3.4zM5.1 12h1.4V8.4h1.3L5.8 6 3.8 8.4h1.3zM9.5 6h1.4v3.6h1.3L10.2 12l-2-2.4h1.3z"/>"##);
glyph!(PLAYING, r##"<path d="M.6 1.8h13.8v4.1h-1.7V3.6H2.4v7.1h3.2v1.8h-5z"/><path d="M9 7.4h4.6c1 0 1.5.5 1.7 1.5l.6 3.2c.1 1-.3 1.6-1 1.6-.6 0-1.1-.4-1.6-1.3H9.3c-.5.9-1 1.3-1.6 1.3-.7 0-1.1-.6-1-1.6l.6-3.2c.2-1 .7-1.5 1.7-1.5zM8.9 8.9v.7h-.7v.9h.7v.7h.9v-.7h.7v-.9h-.7v-.7zM12.6 9.4v1.3h1.3V9.4z"/>"##);
glyph!(WRENCH, r##"<path d="M14.5 4.4a4.2 4.2 0 0 1-5.5 5l-4.9 4.9a1.7 1.7 0 0 1-2.4-2.4l4.9-4.9a4.2 4.2 0 0 1 5-5.5L9.2 3.9l.4 2.5 2.5.4z"/>"##);
glyph!(ACCESS, r##"<path d="M8 .8a7.2 7.2 0 1 0 0 14.4A7.2 7.2 0 1 0 8 .8zM8 2.2a5.8 5.8 0 1 1 0 11.6A5.8 5.8 0 1 1 8 2.2z"/><circle cx="8" cy="4.5" r="1.1"/><path d="M4.3 6h7.4v1.1l-2.3.5v1.6l1.1 3.2-1.2.4L8.2 10h-.4l-1.1 2.8-1.2-.4 1.1-3.2V7.6l-2.3-.5z"/>"##);
glyph!(CONTROLLER, r##"<path d="M3.5 2.8h9c1.5 0 2.3.7 2.6 2.3l.9 5.6c.2 1.7-.4 2.7-1.6 2.7-1 0-1.7-.6-2.7-2.3H4.3c-1 1.7-1.7 2.3-2.7 2.3C.4 13.4-.2 12.4 0 10.7l.9-5.6c.3-1.6 1.1-2.3 2.6-2.3zM4 5v1.2H2.8v1.3H4v1.2h1.3V7.5h1.2V6.2H5.3V5zM10.9 4.7v1.5h1.5V4.7zM9.3 6.6v1.5h1.5V6.6zM12.2 6.9v1.5h1.5V6.9z"/>"##);
// The parts of one.
glyph!(PAD_BUTTONS, r##"<circle cx="8" cy="3" r="2.6"/><circle cx="3" cy="8" r="2.6"/><circle cx="13" cy="8" r="2.6"/><circle cx="8" cy="13" r="2.6"/>"##);
glyph!(PAD_CROSS, r##"<path d="M5.6 1h4.8v4.6H15v4.8h-4.6V15H5.6v-4.6H1V5.6h4.6z"/>"##);
glyph!(PAD_TRIGGER, r##"<path d="M3 14.6V6.4C3 3.2 5 1.2 8.2 1.2h4c.7 0 1 .5.8 1.1-1 2.8-1.2 5.2-.7 7.9l.8 3.2c.2.7-.2 1.2-.9 1.2z"/>"##);
glyph!(PAD_STICK, r##"<path d="M8 .8a7.2 7.2 0 1 1 0 14.4A7.2 7.2 0 0 1 8 .8zM8 2.3a5.7 5.7 0 1 0 0 11.4A5.7 5.7 0 0 0 8 2.3z"/><circle cx="8" cy="8" r="3.9"/>"##);
glyph!(PAD_TOUCH, r##"<path d="M2.6 1.4h10.8c.8 0 1.2.4 1.2 1.2v10.8c0 .8-.4 1.2-1.2 1.2H2.6c-.8 0-1.2-.4-1.2-1.2V2.6c0-.8.4-1.2 1.2-1.2zM2.9 2.9v10.2h10.2V2.9z"/><circle cx="8" cy="8" r="2.4"/>"##);
glyph!(PAD_GYRO, r##"<circle cx="8" cy="8" r="2"/><g fill="none" stroke="#fff" stroke-width="1.3"><ellipse cx="8" cy="8" rx="7.2" ry="3"/><ellipse cx="8" cy="8" rx="3" ry="7.2"/></g>"##);
glyph!(PALETTE, r##"<path d="M8 1.2c4 0 7 2.5 7 5.9 0 2.3-1.7 3.8-4 3.8H9.6c-.9 0-1.3.8-.8 1.6.7 1 .1 2.3-1.3 2.3C3.9 14.8 1 11.9 1 8.1 1 4.2 4.1 1.2 8 1.2zM3.3 8.5a1.2 1.2 0 1 0 2.4 0 1.2 1.2 0 1 0-2.4 0zM4.4 5a1.2 1.2 0 1 0 2.4 0A1.2 1.2 0 1 0 4.4 5zM8 3.9a1.2 1.2 0 1 0 2.4 0A1.2 1.2 0 1 0 8 3.9zM10.9 6.3a1.2 1.2 0 1 0 2.4 0 1.2 1.2 0 1 0-2.4 0z"/>"##);
glyph!(PLUG, r##"<path d="M4.3 1h1.8v3.3h3.8V1h1.8v3.3h1.6v3.3c0 2.2-1.7 4-4 4.4v3H6.7v-3c-2.3-.4-4-2.2-4-4.4V4.3h1.6z"/>"##);
glyph!(ABOUT, r##"<path d="M1.2 8a6.8 6.8 0 1 0 13.6 0A6.8 6.8 0 1 0 1.2 8zM6.9 3.5h2.2v2H6.9zM6.9 6.9h2.2v5.5H6.9z"/>"##);
// On the pages of the settings.
glyph!(CARD, r##"<path d="M.6 3.4h14.8v2.3H.6zM.6 7.1h14.8v6H.6zM1.7 9.3v.9h4.5v-.9zM1.7 10.8v.9h2.6v-.9z"/>"##);
glyph!(PRIVACY, r##"<mask id="m"><path d="M0 0h16v16H0z"/><path d="M3.4 13.7 12.8 2.3" stroke="#000" stroke-width="3.2"/></mask><path mask="url(#m)" d="M0 8c2.2-3.3 4.9-5 8-5s5.8 1.7 8 5c-2.2 3.3-4.9 5-8 5s-5.8-1.7-8-5zM4.9 8a3.1 3.1 0 1 0 6.2 0 3.1 3.1 0 1 0-6.2 0z"/><path d="M3 14 13 2" stroke="#fff" stroke-width="1.3"/>"##);
glyph!(DOTS, r##"<path d="M2 6.7h2.8v2.8H2zM6.6 6.7h2.8v2.8H6.6zM11.2 6.7H14v2.8h-2.8z"/>"##);

// The friends list and the chats. The two people stand 20 points high.
glyph!(FRIEND, r##"<circle cx="5.6" cy="3.6" r="3.2"/><path d="M3.4 7.6h4.4c1.6 0 2.7 1.1 2.7 2.7v4.4c0 .8-.4 1.2-1.2 1.2H1.9c-.8 0-1.2-.4-1.2-1.2v-4.4c0-1.6 1.1-2.7 2.7-2.7z"/>"##);
glyph!(FRIEND_ASKS, r##"<circle cx="9.2" cy="3.6" r="3.2"/><path d="M7 7.6h4.4c1.6 0 2.7 1.1 2.7 2.7v4.4c0 .8-.4 1.2-1.2 1.2H5.6c-.8 0-1.2-.4-1.2-1.2v-4.4c0-1.6 1-2.7 2.6-2.7z"/><path d="M6.2 9.4 3.1 5.2" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round"/>"##);
glyph!(PLUS_ROUND, r##"<path d="M8 0a8 8 0 1 1 0 16A8 8 0 0 1 8 0zM7.3 3.2v4.1H3.2v1.4h4.1v4.1h1.4V8.7h4.1V7.3H8.7V3.2z"/>"##);
glyph!(NEW_CHAT, r##"<path d="M8 0a8 8 0 0 1 6.9 12L16 15.8l-4.6-.6A8 8 0 1 1 8 0zM7.1 4v3.1H4v1.8h3.1V12h1.8V8.9H12V7.1H8.9V4z"/>"##);
glyph!(LOOK, r##"<path d="M6.3.9a5.3 5.3 0 1 0 0 10.6A5.3 5.3 0 1 0 6.3.9zM10.2 10.1l4.7 4.8" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round"/>"##);
glyph!(SNOOZE, r##"<path d="M1 9h4.4L1.2 14h4.6M6 5.4h3.8L6.2 9.8H10M10.6 2h3.8l-3.6 4.2h3.8" fill="none" stroke="#fff" stroke-width="1.1"/>"##);
glyph!(LETTERS_DOWN, r##"<path d="M1 7.4 3.6 1l2.6 6.4M1.9 5.4h3.4M1.4 9.2h4.4l-4.4 5.4h4.6M11.6 1.4V14M8.8 11.2l2.8 3 2.8-3" fill="none" stroke="#fff" stroke-width="1.3"/>"##);
glyph!(CLOCK_DOWN, r##"<path d="M4.6 4.2a3.6 3.6 0 1 0 0 7.2 3.6 3.6 0 1 0 0-7.2zM4.6 5.8V8l1.6 1M12 1.4V14M9.2 11.2l2.8 3 2.8-3" fill="none" stroke="#fff" stroke-width="1.3"/>"##);
glyph!(SEND, r##"<path d="M1 1.6 15.4 8 1 14.4l1.9-5.5L9.6 8 2.9 7.1z"/>"##);
glyph!(CLIP, r##"<path d="M12.8 7.6 7.4 13a3.2 3.2 0 0 1-4.6-4.6L8.7 2.6a2.2 2.2 0 0 1 3.1 3.1l-5.7 5.7a1.1 1.1 0 0 1-1.6-1.6l5-5" fill="none" stroke="#fff" stroke-width="1.3" stroke-linecap="round"/>"##);
glyph!(CROWN, r##"<path d="M1 4l3.6 3L8 2l3.4 5L15 4l-1.4 8.6H2.4z"/>"##);
glyph!(ADD_PERSON, r##"<path d="M6 1.4a2.9 2.9 0 1 1 0 5.8 2.9 2.9 0 0 1 0-5.8zM.8 14.6c0-3.8 1.8-6.2 5.2-6.2s5.2 2.4 5.2 6.2zM12 3h1.6v2h2v1.6h-2v2H12v-2h-2V5h2z"/>"##);
glyph!(BELL_OFF, r##"<path d="M8 1.6c-3 0-4.4 2.1-4.4 4.8v3L1.7 11.6v.9h12.6v-.9l-1.9-2.2v-3C12.4 3.7 11 1.6 8 1.6z"/><path d="M5.9 13.4h4.2c0 1-.9 1.5-2.1 1.5s-2.1-.5-2.1-1.5z"/><path d="M1.4 14.8 14.6 1.6" stroke="#fff" stroke-width="1.8"/>"##);
glyph!(CHANNEL, r##"<path d="M2 3.4h12v1.8H2zM2 7.1h12v1.8H2zM2 10.8h8v1.8H2z"/>"##);
glyph!(SPEAKER, r##"<path d="M1 5.6h2.8L8 2v12l-4.2-3.6H1z"/><path d="M10.4 5.2c1.6 1.4 1.6 4.2 0 5.6M12.4 3.2c2.9 2.5 2.9 7.1 0 9.6" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
// The picker of the chats and what it shows.
glyph!(SMILE, r##"<circle cx="8" cy="8" r="6.7" fill="none" stroke="#fff" stroke-width="1.1"/><path d="M4.6 9.4c.6 1.7 1.8 2.6 3.4 2.6s2.8-.9 3.4-2.6" fill="none" stroke="#fff" stroke-width="1.1" stroke-linecap="round"/><circle cx="5.7" cy="6.1" r="1"/><circle cx="10.3" cy="6.1" r="1"/>"##);
glyph!(FACE, r##"<path d="M8 .8a7.2 7.2 0 1 1 0 14.4A7.2 7.2 0 0 1 8 .8zM5.4 4.9a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4zM10.6 4.9a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4zM3.9 9.2c.4 2.1 2 3.5 4.1 3.5s3.7-1.4 4.1-3.5z"/>"##);
glyph!(RECENT, r##"<circle cx="8" cy="8" r="6.9" fill="none" stroke="#fff" stroke-width="1.3"/><path d="M8 4v4.4l2.7 1.6" fill="none" stroke="#fff" stroke-width="1.3" stroke-linecap="round"/>"##);
glyph!(STICKER, r##"<path d="M3.2 1.2h9.6c1.2 0 2 .8 2 2v5.2h-3.4c-1.8 0-3 1.2-3 3v3.4H3.2c-1.2 0-2-.8-2-2V3.2c0-1.2.8-2 2-2z"/><path d="M14.6 9.8 9.8 14.6v-3c0-1.1.7-1.8 1.8-1.8z"/>"##);
glyph!(COPY_LINK, r##"<path fill-rule="evenodd" d="M5.5 1H14.5V11H12V9.6H13.1V2.4H6.9V3.6H5.5zM1.5 5H10.5V15H1.5zM2.9 6.4V13.6H9.1V6.4z"/>"##);
// Two links of a chain.
glyph!(CHAIN, r##"<path d="m6.4 9.6 3.2-3.2M7.2 4.4l1.9-1.9a3.1 3.1 0 0 1 4.4 4.4l-1.9 1.9M8.8 11.6l-1.9 1.9a3.1 3.1 0 0 1-4.4-4.4l1.9-1.9" fill="none" stroke="#fff" stroke-width="1.7" stroke-linecap="round"/>"##);
glyph!(TRASH, r##"<path d="M5.6 1h4.8l.8 1.6h3v1.8H1.8V2.6h3zM3 5.6h10l-.8 9.4H3.8zM5.5 7.2l.4 6.2h1.2l-.3-6.2zM9.200 7.2l-.3 6.2h1.2l.4-6.2z"/>"##);
glyph!(SPARKLES, r##"<path d="M6.2 3.2 7.7 7.9l4.7 1.5-4.7 1.5-1.5 4.7-1.5-4.7L0 9.4l4.7-1.5zM12.4.4l.9 2.5 2.5.9-2.5.9-.9 2.5-.9-2.5-2.5-.9 2.5-.9zM13 11.2l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5z"/>"##);

glyph!(MICROPHONE, r##"<path d="M8 .8a3 3 0 0 1 3 3v2.8a3 3 0 0 1-6 0V3.8a3 3 0 0 1 3-3zM7.2 12.4h1.6v2.8H7.2z"/><path d="M3.1 9.4c1.2 2 2.8 3 4.9 3s3.7-1 4.9-3" fill="none" stroke="#fff" stroke-width="1.6" stroke-linecap="round"/>"##);
// The player of recordings. Those with a direction point to the left; the other one is the mirror image.
glyph!(PLAY, r##"<path d="M4.1 1.9c.6-.4 1.2-.3 1.7 0l8.2 5.1c.7.5.7 1.5 0 2l-8.2 5.1c-.9.5-1.9 0-1.9-1V2.9c0-.4.1-.8.2-1z"/>"##);
glyph!(PAUSE, r##"<path d="M3.4 2h3.2v12H3.4zM9.4 2h3.2v12H9.4z"/>"##);
glyph!(BACK_10, r##"<path d="M4.2 3H8a5.9 5.9 0 1 1-5.9 5.9" fill="none" stroke="#fff" stroke-width="1.7"/><path d="M5.2 0v5.8L.9 2.9z"/><path d="M5.9 6.7h1.2v4.5H5.9V8.1l-.9.3V7.3zM9.5 6.6c1 0 1.6.7 1.6 1.9v.9c0 1.2-.6 1.9-1.6 1.9s-1.6-.7-1.6-1.9v-.9c0-1.2.6-1.9 1.6-1.9zm0 .9c-.3 0-.5.3-.5.8v1.3c0 .5.2.8.5.8s.5-.3.5-.8V8.3c0-.5-.2-.8-.5-.8z"/>"##);
glyph!(ON_10, r##"<path d="M11.8 3H8a5.9 5.9 0 1 0 5.9 5.9" fill="none" stroke="#fff" stroke-width="1.7"/><path d="M10.8 0v5.8l4.3-2.9z"/><path d="M5.9 6.7h1.2v4.5H5.9V8.1l-.9.3V7.3zM9.5 6.6c1 0 1.6.7 1.6 1.9v.9c0 1.2-.6 1.9-1.6 1.9s-1.6-.7-1.6-1.9v-.9c0-1.2.6-1.9 1.6-1.9zm0 .9c-.3 0-.5.3-.5.8v1.3c0 .5.2.8.5.8s.5-.3.5-.8V8.3c0-.5-.2-.8-.5-.8z"/>"##);
glyph!(TO_MARK_BACK, r##"<path d="M13.6 1.9v12.2L5.7 8zM2.4 1.9h2.1v12.2H2.4z"/>"##);
glyph!(TO_MARK_ON, r##"<path d="M2.4 1.9v12.2L10.3 8zM11.5 1.9h2.1v12.2h-2.1z"/>"##);
glyph!(FULL, r##"<path d="M1.7 1.7h4.7v1.9H3.6v2.8H1.7zM9.6 1.7h4.7v4.7h-1.9V3.6H9.6zM1.7 9.6h1.9v2.8h2.8v1.9H1.7zM12.4 9.6h1.9v4.7H9.6v-1.9h2.8z"/>"##);
glyph!(FULL_OFF, r##"<path d="M4.5 1.7h1.9v4.7H1.7V4.5h2.8zM9.6 1.7h1.9v2.8h2.8v1.9H9.6zM1.7 9.6h4.7v4.7H4.5v-2.8H1.7zM9.6 9.6h4.7v1.9h-2.8v2.8H9.6z"/>"##);
glyph!(QUIET, r##"<path d="M1 5.6h2.8L8 2v12l-4.2-3.6H1z"/><path d="M10.4 5.2c1.6 1.4 1.6 4.2 0 5.6" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
glyph!(MUTED, r##"<path d="M1 5.6h2.8L8 2v12l-4.2-3.6H1z"/><path d="m10.3 5.9 4.2 4.2m0-4.2-4.2 4.2" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
glyph!(SCISSORS, r##"<path d="m5 5.1 10.2 7.3M5 10.9l10.2-7.3" fill="none" stroke="#fff" stroke-width="1.9"/><circle cx="3.3" cy="4.2" r="1.9" fill="none" stroke="#fff" stroke-width="1.4"/><circle cx="3.3" cy="11.8" r="1.9" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
glyph!(CUT_START, r##"<path d="M1.7.9H3v1.9H1.7zM1.7 4H3v1.9H1.7zM1.7 7.1H3V9H1.7zM1.7 10.2H3v1.9H1.7zM1.7 13.3H3v1.9H1.7z"/><path d="M4.5 8.7 11.4 6M8.7 8l.1-3M11.5 8.8l1-2.6" fill="none" stroke="#fff" stroke-width="1.5"/><circle cx="8.5" cy="3" r="1.6" fill="none" stroke="#fff" stroke-width="1.3"/><circle cx="13.1" cy="4.6" r="1.6" fill="none" stroke="#fff" stroke-width="1.3"/><path d="M6.4 11.4h4.4v-1.7l3.7 2.7-3.7 2.7v-1.7H6.4z"/>"##);
glyph!(CUT_END, r##"<path d="M14.3.9H13v1.9h1.3zM14.3 4H13v1.9h1.3zM14.3 7.1H13V9h1.3zM14.3 10.2H13v1.9h1.3zM14.3 13.3H13v1.9h1.3z"/><path d="M11.5 8.7 4.6 6M7.3 8l-.1-3M4.5 8.8l-1-2.6" fill="none" stroke="#fff" stroke-width="1.5"/><circle cx="7.5" cy="3" r="1.6" fill="none" stroke="#fff" stroke-width="1.3"/><circle cx="2.9" cy="4.6" r="1.6" fill="none" stroke="#fff" stroke-width="1.3"/><path d="M9.6 11.4H5.2v-1.7l-3.7 2.7 3.7 2.7v-1.7h4.4z"/>"##);
glyph!(FROM_CUT, r##"<path d="M.8.9h1.3v1.9H.8zM.8 4h1.3v1.9H.8zM.8 7.1h1.3V9H.8zM.8 10.2h1.3v1.9H.8zM.8 13.3h1.3v1.9H.8z"/><path d="M6.9 4.5h2.7a4.7 4.7 0 1 1-4.7 4.7" fill="none" stroke="#fff" stroke-width="1.5"/><path d="M7.5 1.9v5.2L3.8 4.5z"/>"##);
glyph!(ZOOM_IN, r##"<circle cx="6.9" cy="6.9" r="5" fill="none" stroke="#fff" stroke-width="1.3"/><path d="m10.6 10.6 3.6 3.6" stroke="#fff" stroke-width="2.1"/><path d="M6.3 4.5h1.2v1.8h1.8v1.2H7.5v1.8H6.3V7.5H4.5V6.3h1.8z"/>"##);
glyph!(ZOOM_OUT, r##"<circle cx="6.9" cy="6.9" r="5" fill="none" stroke="#fff" stroke-width="1.3"/><path d="m10.6 10.6 3.6 3.6" stroke="#fff" stroke-width="2.1"/><path d="M4.5 6.3h4.8v1.2H4.5z"/>"##);
glyph!(FILM, r##"<path d="M.5 1.8h12.3V11H.5zM1.6 3v1.5h1.2V3zM1.6 5.7v1.5h1.2V5.7zM1.6 8.4v1.5h1.2V8.4zM10.5 3v1.5h1.2V3zM10.5 5.7v1.5h1.2V5.7zM10.5 8.4v1.5h1.2V8.4zM5 4.2v4.4l3.8-2.2z"/><path d="M14.2 4.3h1.3v9.6H2.5v-1.4h11.7z"/>"##);
glyph!(REC, r##"<path d="M.4 1.9h15.2v12.2H.4zM2 5v6h1.2V8.9h.6L4.7 11H6L5 8.7c.5-.3.8-.8.8-1.6C5.8 5.7 5 5 3.7 5zm1.2 1h.5c.6 0 .9.3.9.9s-.3 1-.9 1h-.5zM6.7 5v6h3v-1.1H7.9V8.5h1.5V7.4H7.9V6.1h1.8V5zM12.2 4.9c-1.3 0-1.9.9-1.9 3.1s.6 3.1 1.9 3.1c1.2 0 1.8-.7 1.8-2.1h-1.2c0 .7-.2 1-.6 1-.5 0-.7-.4-.7-2s.2-2 .7-2c.4 0 .6.3.6.9H14c0-1.3-.6-2-1.8-2z"/>"##);
glyph!(PICTURE, r##"<path d="M.9 2.7h14.2v10.7H.9zM11.1 4.5a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6zM2.7 11.6h10l-2.8-3.6-1.2 1.5L6.4 6.7z"/>"##);
glyph!(MARK, r##"<path d="M8 15.4C4.6 11.5 2.9 8.7 2.9 6.3a5.1 5.1 0 0 1 10.2 0c0 2.4-1.7 5.2-5.1 9.1zM8 3.7a2.6 2.6 0 1 0 0 5.2 2.6 2.6 0 0 0 0-5.2z"/>"##);
glyph!(FOLDER, r##"<path d="M1 3h5l1.4 1.7H15V13H1z"/>"##);
glyph!(HOUSE, r##"<path d="M8 2 1 8.4h2V14h3.8V9.8h2.4V14H13V8.4h2z"/>"##);
glyph!(CURVE, r##"<path d="M1.4 1v13.6H15M4 11.2l3.2-3.4 2 1.8L14 4.6M10.8 4.2h3.5v3.5" fill="none" stroke="#fff" stroke-width="1.1"/>"##);
glyph!(PLAY_ROUND, r##"<path d="M1 8a7 7 0 1 0 14 0A7 7 0 1 0 1 8z" fill="none" stroke="#fff" stroke-width="1.1"/><path d="M6.2 5v6L11 8z"/>"##);
// The soundtrack player.
glyph!(SONG_PLAY, r##"<path d="M3 1.2v13.6L14.4 8z"/>"##);
glyph!(SONG_PAUSE, r##"<path d="M3.2 1.6h3.5v12.8H3.2zM9.3 1.6h3.5v12.8H9.3z"/>"##);
glyph!(SONG_BACK, r##"<path d="M2 2.6h2v10.8H2zM14 2.6v10.8L5 8z"/>"##);
glyph!(SONG_NEXT, r##"<path d="M12 2.6h2v10.8h-2zM2 2.6v10.8L11 8z"/>"##);
glyph!(SONG_SHUFFLE, r##"<path d="M.8 4.4h3l6.4 7.2h2.6M.8 11.6h3l1.9-2.1M8.3 6.5l1.9-2.1h2.6" fill="none" stroke="#fff" stroke-width="1.6"/><path d="M12 1.9 15.6 4.4 12 6.9zM12 9.1l3.6 2.5L12 14.1z"/>"##);
glyph!(SONG_REPEAT, r##"<path d="M1.8 8V5.8c0-1 .6-1.6 1.6-1.6h8.4M14.2 8v2.2c0 1-.6 1.6-1.6 1.6H4.2" fill="none" stroke="#fff" stroke-width="1.6"/><path d="M10.8 1.7l3.6 2.5-3.6 2.5zM5.2 9.3 1.6 11.8l3.6 2.5z"/>"##);
glyph!(SONG_REPEAT_ONE, r##"<path d="M1.8 8V5.8c0-1 .6-1.6 1.6-1.6h8.4M14.2 8v2.2c0 1-.6 1.6-1.6 1.6H4.2" fill="none" stroke="#fff" stroke-width="1.6"/><path d="M10.8 1.7l3.6 2.5-3.6 2.5zM5.2 9.3 1.6 11.8l3.6 2.5zM7.3 6h1.5v4.1H7.5V7.3l-.8.2V6.4z"/>"##);
glyph!(DISC, r##"<path d="M8 .8a7.2 7.2 0 1 0 0 14.4A7.2 7.2 0 1 0 8 .8zM6 4.6l5.4-1.2v6.5a1.7 1.5 0 1 1-1.2-1.4V5.5L7.2 6.2v4.9a1.7 1.5 0 1 1-1.2-1.4z"/>"##);
glyph!(SPEAKER_MUTE, r##"<path d="M1 5.6h2.8L8 2v12l-4.2-3.6H1z"/><path d="m10.2 5.8 4.4 4.4M14.6 5.8l-4.4 4.4" fill="none" stroke="#fff" stroke-width="1.5"/>"##);
// Voice chat. The bubble stands for a voice chat to begin, the door with the arrow for one to leave.
glyph!(VOICE, r##"<path d="M3 1.7h10c1 0 1.6.6 1.6 1.6v6c0 1-.6 1.6-1.6 1.6H8.3L4.6 14.4v-3.5H3c-1 0-1.6-.6-1.6-1.6v-6c0-1 .6-1.6 1.6-1.6z" fill="none" stroke="#fff" stroke-width="1.2"/><path d="M4.3 5.3h1.2v2H4.3zM6.3 3.7h1.2v5.2H6.3zM8.3 4.8h1.2v3H8.3zM10.4 5.5h1.2v1.6h-1.2z"/>"##);
glyph!(DOOR, r##"<path d="M9.2 1.7h5v12.6h-5" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
glyph!(ARROW_OUT, r##"<path d="M10.4 8H2M5.4 4.5 1.9 8l3.5 3.5" fill="none" stroke="#fff" stroke-width="1.4"/>"##);
glyph!(MICROPHONE_OFF, r##"<path d="M8 .8a3 3 0 0 1 3 3v2.8a3 3 0 0 1-6 0V3.8a3 3 0 0 1 3-3zM7.2 12.4h1.6v2.8H7.2z" opacity=".55"/><path d="M3.1 9.4c1.2 2 2.8 3 4.9 3s3.7-1 4.9-3" fill="none" stroke="#fff" stroke-width="1.6" stroke-linecap="round" opacity=".55"/><path d="M1.8 14.6 14.2 1.4" stroke="#fff" stroke-width="1.7"/>"##);
glyph!(HEADPHONES, r##"<path d="M2.2 9.6V8a5.8 5.8 0 0 1 11.6 0v1.6" fill="none" stroke="#fff" stroke-width="1.7"/><path d="M1.4 8.8h3.2v5.6H3c-1 0-1.6-.6-1.6-1.6zM11.4 8.8h3.2v4c0 1-.6 1.6-1.6 1.6h-1.6z"/>"##);
glyph!(HEADPHONES_OFF, r##"<path d="M2.2 9.6V8a5.8 5.8 0 0 1 11.6 0v1.6" fill="none" stroke="#fff" stroke-width="1.7" opacity=".55"/><path d="M1.4 8.8h3.2v5.6H3c-1 0-1.6-.6-1.6-1.6zM11.4 8.8h3.2v4c0 1-.6 1.6-1.6 1.6h-1.6z" opacity=".55"/><path d="M1.8 14.6 14.2 1.4" stroke="#fff" stroke-width="1.7"/>"##);

/// Paint `glyph` over `rect`.
pub fn paint(ui: &Ui, rect: Rect, glyph: Glyph, color: Color32) {
    egui::Image::from_bytes(glyph.0, glyph.1.as_bytes()).tint(color).paint_at(ui, rect);
}

/// [`paint`], turned by `angle` degrees around the middle of the upper edge.
pub fn paint_turned(ui: &Ui, rect: Rect, glyph: Glyph, color: Color32, angle: f32) {
    if angle == 0.0 {
        return paint(ui, rect, glyph, color);
    }
    let image = egui::Image::from_bytes(glyph.0, glyph.1.as_bytes()).tint(color);
    image.rotate(angle.to_radians(), egui::vec2(0.5, 0.0)).paint_at(ui, rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_an_svg_that_loads() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        for (uri, svg) in [
            DYNAMIC, BACK, FORWARD, NEWS, BELL, SCREEN, ADD, DOWNLOAD, FRIENDS, LOCK, MINIMISE, MAXIMISE, RESTORE, COG, ADD_ROUND, READY, GRIP, UNFOLD, FOLD, PENCIL,
            INSTALL, CLOSE, INFO, HEART, TO_TOP, CLOUD, CLOUD_DONE, CLOUD_WRONG, CLOCK, TROPHY, TOOLS, PERSON, PEOPLE, BURST, PAD, HIDDEN, MORE, PENGUIN,
            PLAYER, TOOL, PUZZLE, SPHERE, DONE, STAR, RETRY, PAPER, ALERT, ACCOUNT, CONTACTS, FAMILY, ADULT, CHILD, SHIELD, NOTICE, CART, GRID, SAVE, DRIVE, CLOUD_SYNC, PLAYING, WRENCH, ACCESS,
            CONTROLLER, PALETTE, PLUG, ABOUT, CARD, PRIVACY, DOTS, LINES, THUMB, THUMB_DOWN, BUBBLE, NOTE, SEARCH, CALENDAR, HANDHELD, CARDS, CAST, HEADSET,
            RELOAD, RELOAD_PAGE, WATCH, LENS, PHONE, MAIL, COMMENT, MESSAGE, TAG, LAYERS, GIFT, SWAP,
            FRIEND, FRIEND_ASKS, PLUS_ROUND, NEW_CHAT, LOOK, SNOOZE, LETTERS_DOWN, CLOCK_DOWN, SEND, CLIP, CROWN, ADD_PERSON, BELL_OFF, CHANNEL, SPEAKER, MICROPHONE, BUBBLES, ENVELOPE, PIN, PIN_ASLANT, RIBBON, FLAG, STAR_LINE,
            HOUSE, CURVE, PLAY_ROUND, SONG_PLAY, SONG_PAUSE, SONG_BACK, SONG_NEXT, SONG_SHUFFLE, SONG_REPEAT, SONG_REPEAT_ONE, DISC, SPEAKER_MUTE,
            VOICE, DOOR, ARROW_OUT, MICROPHONE_OFF, HEADPHONES, HEADPHONES_OFF,
            PLAY, PAUSE, BACK_10, ON_10, TO_MARK_BACK, TO_MARK_ON, FULL, FULL_OFF, QUIET, MUTED, SCISSORS, CUT_START, CUT_END, FROM_CUT, ZOOM_IN, ZOOM_OUT, FILM, REC, PICTURE, MARK, FOLDER,
            SMILE, FACE, RECENT, STICKER, COPY_LINK, CHAIN, TRASH, SPARKLES,
        ] {
            ctx.include_bytes(uri, svg.as_bytes());
            let image = ctx.try_load_image(uri, egui::load::SizeHint::Size { width: 16, height: 16, maintain_aspect_ratio: true });
            match image {
                Ok(egui::load::ImagePoll::Ready { image }) => assert!(image.pixels.iter().any(|p| p.a() > 100), "{uri} is empty"),
                Ok(_) => panic!("{uri} is still loading"),
                Err(e) => panic!("{uri}: {e}"),
            }
        }
    }
}

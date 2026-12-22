//! Fonty wkompilowane w program: Google Sans Flex (OFL) jako „Atoll Sans” i „Atoll Clock” oraz Material Symbols
//! Rounded (Apache 2.0) jako „Atoll Icons”. Pliki, licencje i skrypt, który je przyciął, są w `fonts/`.

use windows::{Win32::Graphics::DirectWrite::*, core::*};

const FILES: [&[u8]; 6] = [
    include_bytes!("../fonts/AtollSans-Regular.ttf"),
    include_bytes!("../fonts/AtollSans-Medium.ttf"),
    include_bytes!("../fonts/AtollSans-Bold.ttf"),
    include_bytes!("../fonts/AtollClock.ttf"),
    include_bytes!("../fonts/AtollIcons.ttf"),
    include_bytes!("../fonts/AtollIconsFill.ttf"),
];

pub fn collection(dw: &IDWriteFactory) -> Result<IDWriteFontCollection1> {
    unsafe {
        let dw: IDWriteFactory5 = dw.cast()?;
        let loader = dw.CreateInMemoryFontFileLoader()?;
        dw.RegisterFontFileLoader(&loader)?;
        let set = dw.CreateFontSetBuilder()?;
        for f in FILES {
            // Właściciel danych = „nie kopiuj”; bajty są w exe do końca programu, więc wystarczy dowolny obiekt.
            set.AddFontFile(&loader.CreateInMemoryFontFileReference(&dw, f.as_ptr().cast(), f.len() as u32, &loader)?)?;
        }
        dw.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)
    }
}

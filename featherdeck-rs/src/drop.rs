//! Pliki przeciągane z innych programów. Gdy góra jest schowana, na czas przeciągania pojawia się u góry mały pasek,
//! a plik nad nim (albo nad zwiniętą wyspą) otwiera od razu samą półkę.

use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

thread_local! {
    /// Plik wyciągany z naszej półki: nie ma po co wracać na nią drugi raz.
    pub static OWN: Cell<bool> = const { Cell::new(false) };
}

const FILES: FORMATETC = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };

#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
    /// Rysuje miniaturę pliku także nad naszym oknem.
    helper: Option<IDropTargetHelper>,
    files: Cell<bool>,
}

pub fn target(hwnd: HWND) -> IDropTarget {
    Target { hwnd, helper: unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok(), files: Cell::new(false) }.into()
}

pub fn start(hwnd: HWND) {
    if let Err(e) = unsafe { RegisterDragDrop(hwnd, &target(hwnd)) } {
        crate::log(&format!("Przyjmowanie plików: {e}"));
    }
}

pub fn stop(hwnd: HWND) {
    let _ = unsafe { RevokeDragDrop(hwnd) };
}

/// Czy ktoś coś właśnie przeciąga: Windows pokazuje wtedy miniaturę w osobnym oknie.
/// shortcut: programy bez miniatury (np. niektóre archiwizery) nie wywołają paska; dla nich trzeba najpierw wysunąć wyspę.
pub fn in_progress() -> bool {
    !OWN.get() && unsafe { FindWindowW(w!("SysDragImage"), None).is_ok_and(|w| IsWindowVisible(w).as_bool()) }
}

impl Target {
    /// Półka tylko zapamiętuje ścieżki, więc nigdy nie zgłasza przeniesienia: po nim program źródłowy usunąłby plik.
    fn answer(&self, effect: *mut DROPEFFECT) -> DROPEFFECT {
        unsafe {
            let allowed = *effect;
            *effect = if !self.files.get() {
                DROPEFFECT_NONE
            } else if allowed.contains(DROPEFFECT_COPY) {
                DROPEFFECT_COPY
            } else {
                allowed & DROPEFFECT_LINK
            };
            *effect
        }
    }
}

fn point(p: &POINTL) -> POINT {
    POINT { x: p.x, y: p.y }
}

fn files(data: &IDataObject) -> Result<Vec<String>> {
    unsafe {
        let mut medium = data.GetData(&FILES)?;
        let list = crate::tools::files_in(HDROP(medium.u.hGlobal.0));
        ReleaseStgMedium(&mut medium);
        Ok(list)
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let data = data.ok()?;
        self.files.set(!OWN.get() && unsafe { data.QueryGetData(&FILES) } == S_OK);
        let effect = self.answer(effect);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragEnter(self.hwnd, data, &point(p), effect) };
        }
        if effect != DROPEFFECT_NONE {
            crate::files_over();
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = self.answer(effect);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragOver(&point(p), effect) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragLeave() };
        }
        crate::files_left();
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let data = data.ok()?;
        let answer = self.answer(effect);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.Drop(data, &point(p), answer) };
        }
        crate::files_left();
        if answer != DROPEFFECT_NONE {
            match files(data) {
                Ok(list) => crate::files_dropped(list),
                Err(e) => {
                    unsafe { *effect = DROPEFFECT_NONE };
                    crate::log(&format!("Upuszczone pliki: {e}"));
                }
            }
        }
        Ok(())
    }
}

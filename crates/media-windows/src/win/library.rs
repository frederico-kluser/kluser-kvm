//! O que toda conversa com o Windows usa: funções achadas pelo nome, objetos criados por ele e o COM.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows::Win32::Foundation::E_POINTER;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR, Result};

/// Uma função de uma biblioteca do sistema, que fica carregada até o programa acabar.
///
/// # Safety
///
/// `F` é o ponteiro para uma função como a que tem esse nome.
pub unsafe fn function<F: Copy>(library: PCWSTR, name: PCSTR) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    // SAFETY: os nomes são fixos, acabam em zero e só são procurados na pasta do sistema. O tipo é a promessa de
    // quem chama, e tem o tamanho de um ponteiro.
    unsafe {
        let library = LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let found = GetProcAddress(library, name)?;
        Some(std::mem::transmute_copy(&found))
    }
}

/// Recebe um objeto que `make` cria.
///
/// # Safety
///
/// Se `make` dá certo, o que ela escreve é nulo ou um `T` com uma referência que passa a ser de quem chama.
pub unsafe fn made<T: Interface>(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T> {
    let mut raw = null_mut();
    make(&mut raw).ok()?;
    if raw.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: não é nulo, e o resto é a promessa de quem chama.
    Ok(unsafe { T::from_raw(raw) })
}

/// Liga o COM para todas as threads do programa, até ele acabar. `false` se não deu.
///
/// Se o COM se desligasse entre uma captura e outra, as bibliotecas do sistema sairiam da memória, e a crate
/// `windows` continuaria com o endereço de objetos delas.
pub fn start_com() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    // SAFETY: só soma um uso, que nunca é devolvido.
    *STARTED.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok())
}

/// O COM de uma thread que atende janelas, até isto ser descartado. Os outros não precisam de nada além de
/// [`start_com`].
pub struct Apartment(PhantomData<*const ()>);

impl Apartment {
    pub fn enter() -> Result<Self> {
        // SAFETY: a saída é na mesma thread, porque isto não muda de thread.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: desfaz a entrada feita em `enter`.
        unsafe { RoUninitialize() };
    }
}

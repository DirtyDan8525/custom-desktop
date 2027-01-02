//! Files that come onto the shelf and go off it again, by dragging. Also finds out where the
//! files of the shelf are now. See `cd_core::shelf` for what is remembered.

use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use cd_core::shelf::{Found, Item, Mark, answer};
use windows::Win32::Foundation::{
    CloseHandle, DRAGDROP_S_CANCEL, E_INVALIDARG, ERROR_BAD_NETPATH, ERROR_BAD_PATHNAME,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_DRIVE, ERROR_NOT_READY, ERROR_PATH_NOT_FOUND, HANDLE, HWND, POINTL,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ExtendedFileIdType, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_128,
    FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    OPEN_EXISTING, OpenFileById, VOLUME_NAME_DOS,
};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    OleInitialize, OleUninitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, DragQueryFileW, HDROP, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
    SHParseDisplayName,
};
use windows::core::{HSTRING, PCWSTR, Ref, Result, implement_decl};

/// The mark of a file or folder. `None` when its drive gives none, or when it cannot be opened.
pub fn mark(path: &Path) -> Option<Mark> {
    File::open(path).ok()?.mark()
}

/// Where an item of the shelf is now. Can take seconds for a network drive that is away, so call
/// it on a background thread.
pub fn look(item: &Item) -> Found {
    let error = match File::open(&item.path) {
        Ok(file) => return Found::Here(file.mark()),
        Err(error) => error.code(),
    };
    let missing = [
        ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND,
        ERROR_NOT_READY,
        ERROR_INVALID_DRIVE,
        ERROR_BAD_NETPATH,
        ERROR_BAD_PATHNAME,
    ];
    if !missing.iter().any(|missing| error == missing.to_hresult()) {
        // Something is there, but we may not open it.
        return Found::Here(None);
    }
    // Any folder on the drive tells Windows which drive to search.
    let Some(folder) = item.path.ancestors().skip(1).find_map(|folder| File::open(folder).ok()) else {
        return Found::NoDrive;
    };
    let Some(mark) = item.mark else { return Found::Nothing };
    if folder.mark().is_some_and(|folder| folder.drive != mark.drive) {
        // Another USB stick has the same letter now.
        return Found::NoDrive;
    }
    match folder.find(&mark).and_then(|file| file.path()) {
        Some(path) => Found::Moved(path),
        None => Found::Nothing,
    }
}

struct File(HANDLE);

impl File {
    /// Only to ask about it, so this works for files that are in use, and never downloads a file
    /// that is only in the cloud.
    fn open(path: &Path) -> Result<Self> {
        let path = HSTRING::from(path.as_os_str());
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        // The first also allows folders.
        let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
        unsafe { CreateFileW(&path, FILE_READ_ATTRIBUTES.0, share, None, OPEN_EXISTING, flags, None) }
            .map(Self)
    }

    fn mark(&self) -> Option<Mark> {
        let mut info = FILE_ID_INFO::default();
        let size = size_of::<FILE_ID_INFO>() as u32;
        unsafe { GetFileInformationByHandleEx(self.0, FileIdInfo, (&raw mut info).cast(), size) }.ok()?;
        Some(Mark { drive: info.VolumeSerialNumber, file: info.FileId.Identifier })
    }

    fn find(&self, mark: &Mark) -> Option<Self> {
        let id = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { ExtendedFileId: FILE_ID_128 { Identifier: mark.file } },
        };
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
        unsafe { OpenFileById(self.0, &id, FILE_READ_ATTRIBUTES.0, share, None, flags) }.ok().map(Self)
    }

    fn path(&self) -> Option<PathBuf> {
        let mut path = vec![0; 1024];
        loop {
            let length = unsafe { GetFinalPathNameByHandleW(self.0, &mut path, VOLUME_NAME_DOS) } as usize;
            match length {
                0 => return None,
                _ if length > path.len() => path.resize(length, 0),
                _ => {
                    path.truncate(length);
                    return Some(usual(&OsString::from_wide(&path)));
                }
            }
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Without the `\\?\` that Windows puts in front, which many programs do not understand.
fn usual(path: &OsString) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => PathBuf::from(path),
    }
}

/// What happens above the window while something is dragged. Places are in pixels on the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drag {
    /// Files are held here. Comes again with every move.
    Over { x: i32, y: i32 },
    /// They went away, or the drag was called off.
    Left,
    /// Look up the mark of each one on a background thread, then add them to the shelf.
    Dropped(Vec<PathBuf>),
}

/// Lets a window take files until this is dropped. Anything else that is dragged, such as text or
/// a mail from Outlook, is refused, because there is no file to point to.
pub struct DropTarget {
    window: HWND,
    _ole: Ole,
}

impl DropTarget {
    /// Call it on the thread of the window, and drop it there before the window is destroyed.
    /// `news` runs on that thread. Needs the thread to be a COM apartment, as in `app.rs`.
    pub fn register(window: HWND, news: impl Fn(Drag) + 'static) -> Result<Self> {
        let ole = Ole::start()?;
        unsafe { RegisterDragDrop(window, &target(news)) }?;
        Ok(Self { window, _ole: ole })
    }
}

impl Drop for DropTarget {
    fn drop(&mut self) {
        let _ = unsafe { RevokeDragDrop(self.window) };
    }
}

struct Ole;

impl Ole {
    fn start() -> Result<Self> {
        unsafe { OleInitialize(None) }.map(|()| Self)
    }
}

impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

fn target(news: impl Fn(Drag) + 'static) -> IDropTarget {
    Target(OneThread { news: Box::new(news), welcome: Default::default() }).into()
}

struct Target(OneThread);

struct OneThread {
    news: Box<dyn Fn(Drag)>,
    /// Whether what is held above us has files.
    welcome: Cell<bool>,
}

// COM objects have to be both, but Windows only calls a drop target on the thread of its window.
unsafe impl Send for OneThread {}
unsafe impl Sync for OneThread {}

implement_decl! { impl Target as Target_Impl: [IDropTarget] }

impl Target_Impl {
    /// Windows puts in what the other program allows, and gets back what we would do.
    unsafe fn reply(&self, effect: *mut DROPEFFECT) {
        if let Some(effect) = unsafe { effect.as_mut() } {
            *effect =
                if self.0.welcome.get() { DROPEFFECT(answer(effect.0 as _) as _) } else { DROPEFFECT_NONE };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Only whether there are any. Some programs make the list when it is asked for.
        self.0.welcome.set(unsafe { data.ok()?.QueryGetData(&file_list()) }.0 == 0);
        unsafe { self.reply(effect) };
        if self.0.welcome.get() {
            (self.0.news)(Drag::Over { x: at.x, y: at.y });
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { self.reply(effect) };
        if self.0.welcome.get() {
            (self.0.news)(Drag::Over { x: at.x, y: at.y });
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.0.welcome.replace(false) {
            (self.0.news)(Drag::Left);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe { self.reply(effect) };
        if self.0.welcome.replace(false) {
            let files = files(data.ok()?).unwrap_or_default();
            (self.0.news)(if files.is_empty() { Drag::Left } else { Drag::Dropped(files) });
        }
        Ok(())
    }
}

fn file_list() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0 as _,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0 as _,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as _,
    }
}

fn files(data: &IDataObject) -> Result<Vec<PathBuf>> {
    unsafe {
        let mut medium = data.GetData(&file_list())?;
        let list = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(list, u32::MAX, None);
        let file = |index| {
            let mut path = vec![0; DragQueryFileW(list, index, None) as usize + 1];
            let length = DragQueryFileW(list, index, Some(&mut path)) as usize;
            PathBuf::from(OsString::from_wide(&path[..length]))
        };
        let files = (0..count).map(file).collect();
        ReleaseStgMedium(&mut medium);
        Ok(files)
    }
}

/// Call it when the mouse moves away with its button down on a file of the shelf. Returns when the
/// button is let go, and the window keeps working in the meantime. True when something took the
/// files.
///
/// Other programs may copy the files or link to them, but not move them. So Explorer makes a copy,
/// even on the same drive.
pub fn drag_out(window: HWND, paths: &[&Path]) -> Result<bool> {
    let _ole = Ole::start()?;
    let data = data(paths)?;
    // Windows makes the picture under the mouse.
    match unsafe { SHDoDragDrop(Some(window), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK) } {
        Ok(effect) => Ok(effect != DROPEFFECT_NONE),
        Err(error) if error.code() == DRAGDROP_S_CANCEL => Ok(false),
        Err(error) => Err(error),
    }
}

/// The same that Explorer hands out. The files can be in different folders.
fn data(paths: &[&Path]) -> Result<IDataObject> {
    let ids: Vec<Id> = paths.iter().filter_map(|path| Id::of(path).ok()).collect();
    if ids.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let list: Vec<*const ITEMIDLIST> = ids.iter().map(|id| id.0.cast_const()).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&list)?.BindToHandler(None, &BHID_DataObject) }
}

struct Id(*mut ITEMIDLIST);

impl Id {
    fn of(path: &Path) -> Result<Self> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut id = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut id, 0, None) }?;
        Ok(Self(id))
    }
}

impl Drop for Id {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("cd-shelf-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        // The folder for temporary files can have a shortened name.
        usual(&fs::canonicalize(folder).unwrap().into_os_string())
    }

    #[test]
    fn finds_moved_files_and_folders() {
        let folder = folder("moved");
        let (old, new) = (folder.join("Über us.txt"), folder.join("deep").join("new name.txt"));
        fs::write(&old, "hello").unwrap();
        let item = |path: &Path| Item { path: path.into(), mark: mark(path), state: Default::default() };
        let (file, inside) = (item(&old), item(&folder));
        assert!(file.mark.is_some());
        assert_eq!(look(&file), Found::Here(file.mark));
        assert_eq!(look(&inside), Found::Here(inside.mark));

        fs::create_dir(folder.join("deep")).unwrap();
        fs::rename(&old, &new).unwrap();
        assert_eq!(look(&file), Found::Moved(new.clone()));
        fs::remove_file(&new).unwrap();
        assert_eq!(look(&file), Found::Nothing);
        assert_eq!(look(&Item { mark: None, ..file.clone() }), Found::Nothing);

        let other = Mark { drive: 1, file: [0; 16] };
        assert_eq!(look(&Item { mark: Some(other), ..file }), Found::NoDrive);
        assert_eq!(look(&item(Path::new(r"Q:\nothing\here.txt"))), Found::NoDrive);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn hands_out_files_and_takes_them() {
        let _ole = Ole::start().unwrap();
        let folder = folder("drag");
        let paths = [folder.join("one.txt"), folder.join("deep").join("two.txt")];
        fs::create_dir(folder.join("deep")).unwrap();
        paths.iter().for_each(|path| fs::write(path, "hello").unwrap());
        let data = data(&[&paths[0], &paths[1], Path::new(r"Q:\gone.txt")]).unwrap();
        assert_eq!(files(&data).unwrap(), paths);

        let seen = Rc::new(RefCell::new(vec![]));
        let news = seen.clone();
        let target = target(move |drag| news.borrow_mut().push(drag));
        let at = POINTL { x: 3, y: 4 };
        let mut effect = DROPEFFECT(7);
        unsafe {
            target.DragEnter(&data, MODIFIERKEYS_FLAGS(1), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_LINK);
            effect = DROPEFFECT_COPY;
            target.Drop(&data, MODIFIERKEYS_FLAGS(0), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            target.DragLeave().unwrap();
        }
        assert_eq!(*seen.borrow(), [Drag::Over { x: 3, y: 4 }, Drag::Dropped(paths.to_vec())]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn usual_paths() {
        let usual = |path: &str| usual(&path.into()).to_str().unwrap().to_owned();
        assert_eq!(usual(r"\\?\C:\a\b"), r"C:\a\b");
        assert_eq!(usual(r"\\?\UNC\server\share\b"), r"\\server\share\b");
        assert_eq!(usual(r"D:\x"), r"D:\x");
    }
}

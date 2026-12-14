#![allow(dead_code)] // Removed once Task 3/4 wire the bind and nested vector APIs.

//! A small safe layer over DuckDB 2.0's v2 C API: just what this extension
//! needs to register its scalars, aggregates and table macros with their docs,
//! read VARCHAR arguments, and write its results.
//!
//! Every v2 call returns a `DUCKDB_V2_ERROR` and takes an error slot. [`v2!`]
//! passes a slot of our own, initialised to NULL; on failure DuckDB allocates an
//! error info into it, which we read and then destroy, since a slot we pass is
//! ours to clean up. The only slots we do not own are the ones DuckDB hands to a
//! callback or to the entrypoint: those are written with
//! `error_info_set_code`/`set_text` and never destroyed.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe, UnwindSafe};
use std::ptr;

use finetype_duckdb_sys::*;

/// Calls a v2 API function with a fresh error slot appended, turning a failure
/// into `Err` with DuckDB's text. Must be used inside an `unsafe` block in a
/// function returning `Result<_, String>`.
macro_rules! v2 {
    ($f:ident($($arg:expr),* $(,)?)) => {{
        let f = finetype_duckdb_sys::api()
            .$f
            .ok_or(concat!(stringify!($f), " is missing from DuckDB's API table"))?;
        let mut err: finetype_duckdb_sys::duckdb_v2_error_info_handle = std::ptr::null_mut();
        let code = f($($arg,)* &mut err);
        $crate::capi::check(code, err, stringify!($f))
    }};
}
/// Turns a call's return code into a `Result`, consuming the error info DuckDB
/// wrote into our slot on failure.
///
/// # Safety
///
/// `err` is NULL or an error info DuckDB allocated into a slot we passed.
pub(crate) unsafe fn check(
    code: DUCKDB_V2_ERROR,
    mut err: duckdb_v2_error_info_handle,
    call: &str,
) -> Result<(), String> {
    let result = if code == DUCKDB_V2_ERROR_DUCKDB_V2_ERROR_NONE {
        Ok(())
    } else {
        // SAFETY: `err` is NULL or a live info, per this function's contract.
        Err(unsafe { error_text(err) }
            .unwrap_or_else(|| format!("{call} failed with DuckDB error code {code}")))
    };
    if !err.is_null() {
        if let Some(destroy) = api().duckdb_v2_error_info_destroy {
            // SAFETY: the info was allocated into our slot, so it is ours to free.
            unsafe { destroy(&mut err) };
        }
    }
    result
}

/// The text of an error info, or `None` if there is none to read.
///
/// # Safety
///
/// `err` is NULL or a live error info.
unsafe fn error_text(err: duckdb_v2_error_info_handle) -> Option<String> {
    if err.is_null() {
        return None;
    }
    let get_text = api().duckdb_v2_error_info_get_text?;
    let mut text = duckdb_v2_str {
        ptr: ptr::null(),
        len: 0,
    };
    // SAFETY: `err` is live; `text` receives a view borrowed from it.
    let code = unsafe { get_text(err, &mut text) };
    if code != DUCKDB_V2_ERROR_DUCKDB_V2_ERROR_NONE || text.ptr.is_null() || text.len == 0 {
        return None;
    }
    // SAFETY: DuckDB's view points at `len` bytes that live as long as `err`.
    let bytes = unsafe { std::slice::from_raw_parts(text.ptr.cast::<u8>(), text.len as usize) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// A borrowed view of `text`, valid while `text` is.
fn view(text: &str) -> duckdb_v2_str {
    duckdb_v2_str {
        ptr: text.as_ptr().cast(),
        len: text.len() as idx_t,
    }
}

/// Runs `f`, turning a panic into `Err("finetype panicked: <message>")`, so
/// nothing unwinds across an `extern "C"` boundary.
pub fn guard<T>(f: impl FnOnce() -> Result<T, String> + UnwindSafe) -> Result<T, String> {
    match catch_unwind(f) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("a panic with no message");
            Err(format!("finetype panicked: {message}"))
        }
    }
}

/// Writes an error into a slot DuckDB owns. The slot is borrowed, never
/// destroyed.
///
/// # Safety
///
/// `err` is NULL or a slot DuckDB handed to a callback or to the entrypoint.
pub unsafe fn report(err: *mut duckdb_v2_error_info_handle, message: &str) {
    if err.is_null() {
        return;
    }
    // SAFETY: the caller guarantees `err` is a live slot.
    let info = unsafe { *err };
    let api = api();
    if let (Some(set_code), Some(set_text)) = (
        api.duckdb_v2_error_info_set_code,
        api.duckdb_v2_error_info_set_text,
    ) {
        // SAFETY: `info` is DuckDB's live info; set_text copies the view, and
        // both accept a NULL info as a no-op.
        unsafe {
            set_code(info, DUCKDB_V2_ERROR_DUCKDB_V2_ERROR_INPUT_INVALID);
            set_text(info, &view(message));
        }
    }
}

/// Runs a callback body inside [`guard`] and writes an `Err` or a panic into
/// the error slot DuckDB gave the callback, which DuckDB raises as the query's
/// error once the callback returns.
///
/// # Safety
///
/// `err` is NULL or the slot DuckDB handed to the calling callback.
pub unsafe fn run_callback(
    err: *mut duckdb_v2_error_info_handle,
    f: impl FnOnce() -> Result<(), String>,
) {
    if let Err(message) = guard(AssertUnwindSafe(f)) {
        // `report` calls `api()`, which panics if `init` never ran, so it is
        // guarded too; if it panics there is nothing left to report through.
        // SAFETY: per this function's contract.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { report(err, &message) }));
    }
}

/// What `duckdb_functions()` reports for a function, besides its signature.
pub struct Docs<'a> {
    pub description: &'a str,
    pub example: &'a str,
    pub category: &'a str,
}

/// What registration needs from the entrypoint's input: the extension to
/// register on, and a factory to create functions and types through. Both are
/// borrowed from the input and valid only until the entrypoint returns.
pub struct Registrar {
    extension: duckdb_v2_extension_handle,
    factory: duckdb_v2_factory_handle,
}

impl Registrar {
    /// Takes the extension from `input` and the factory from `input.context`.
    ///
    /// # Safety
    ///
    /// `input` is the live input DuckDB passed to the entrypoint,
    /// `finetype_duckdb_sys::init` has succeeded on it, and the `Registrar` is
    /// dropped before the entrypoint returns.
    pub unsafe fn from_input(input: *mut duckdb_v2_extension_input) -> Result<Self, String> {
        // SAFETY: the caller guarantees `input` is live.
        let input = unsafe { &*input };
        let mut factory: duckdb_v2_factory_handle = ptr::null_mut();
        // SAFETY: `input.context` is the entrypoint's live context.
        unsafe { v2!(duckdb_v2_context_get_factory(input.context, &mut factory)) }?;
        Ok(Self {
            extension: input.extension,
            factory,
        })
    }

    /// Parses SQL type text into an owned type.
    fn create_type(&self, text: &str) -> Result<OwnedType, String> {
        let mut handle: duckdb_v2_logical_type_handle = ptr::null_mut();
        // SAFETY: `factory` is live for the Registrar's life (see `from_input`).
        unsafe {
            v2!(duckdb_v2_factory_create_type_from_text(
                self.factory,
                &view(text),
                &mut handle
            ))
        }?;
        Ok(OwnedType(handle))
    }

    /// The ANY type, which a macro parameter takes: SQL type text cannot name it.
    fn any_type(&self) -> Result<OwnedType, String> {
        let mut handle: duckdb_v2_logical_type_handle = ptr::null_mut();
        // SAFETY: `factory` is live for the Registrar's life; ANY takes no
        // type parameters, so the two arrays are NULL with a zero count.
        unsafe {
            v2!(duckdb_v2_factory_create_type_from_id(
                self.factory,
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ANY,
                ptr::null(),
                ptr::null(),
                0,
                &mut handle
            ))
        }?;
        Ok(OwnedType(handle))
    }

    /// A NULL of type `ty`, used as an optional parameter's default.
    fn null_value(&self, ty: &OwnedType) -> Result<OwnedValue, String> {
        let mut handle: duckdb_v2_value_handle = ptr::null_mut();
        // SAFETY: `factory` and `ty` are live; the type is copied into the value.
        unsafe { v2!(duckdb_v2_value_create_null(self.factory, ty.0, &mut handle)) }?;
        Ok(OwnedValue(handle))
    }
}

/// A logical type we created or received ownership of, destroyed on drop.
pub struct OwnedType(duckdb_v2_logical_type_handle);

impl OwnedType {
    /// The logical type's kind (`DUCKDB_V2_LOGICAL_TYPE_ID_*`).
    pub fn id(&self) -> Result<DUCKDB_V2_LOGICAL_TYPE_ID, String> {
        let mut id: DUCKDB_V2_LOGICAL_TYPE_ID =
            DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_INVALID;
        // SAFETY: `self.0` is a live logical type we own.
        unsafe { v2!(duckdb_v2_logical_type_get_id(self.0, &mut id)) }?;
        Ok(id)
    }

    /// The alias when set (e.g. `"JSON"`), otherwise the canonical name of the
    /// type id.
    pub fn name(&self) -> Result<String, String> {
        let mut ident = duckdb_v2_identifier_t {
            ptr: ptr::null(),
            len: 0,
        };
        // SAFETY: `self.0` is live; the borrowed view lives until `self` drops.
        unsafe { v2!(duckdb_v2_logical_type_get_name(self.0, &mut ident)) }?;
        Ok(unsafe { str_view_to_string(&ident) })
    }

    /// DuckDB's formatted SQL text for this type (e.g. `STRUCT(a INTEGER)`,
    /// `DECIMAL(10,2)`, `GEOMETRY('OGC:CRS84')`).
    pub fn to_text(&self) -> Result<String, String> {
        let mut len: idx_t = 0;
        // SAFETY: `self.0` is live; `out_text = NULL` queries the exact length.
        unsafe {
            v2!(duckdb_v2_logical_type_to_text(
                self.0,
                ptr::null_mut(),
                0,
                &mut len
            ))
        }?;
        let byte_len = len as usize;
        let mut buf = vec![0u8; byte_len + 1];
        let mut written: idx_t = 0;
        // SAFETY: `buf` has capacity `byte_len + 1` bytes, including the NUL.
        unsafe {
            v2!(duckdb_v2_logical_type_to_text(
                self.0,
                buf.as_mut_ptr().cast(),
                buf.len() as idx_t,
                &mut written
            ))
        }?;
        let n = (written as usize).min(byte_len);
        Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
    }

    /// Number of value parameters on this logical type (fields on STRUCT/TUPLE,
    /// members on UNION, width+scale on DECIMAL, element+size on ARRAY,
    /// entries on ENUM, etc.).
    pub fn param_count(&self) -> Result<usize, String> {
        let mut count: idx_t = 0;
        // SAFETY: `self.0` is live.
        unsafe { v2!(duckdb_v2_logical_type_get_param_count(self.0, &mut count)) }?;
        Ok(count as usize)
    }

    /// Parameter `index` as `(optional_name, owned_value)`.
    pub fn param(&self, index: usize) -> Result<(Option<String>, OwnedValue), String> {
        let mut name = duckdb_v2_identifier_t {
            ptr: ptr::null(),
            len: 0,
        };
        let mut value: duckdb_v2_value_handle = ptr::null_mut();
        // SAFETY: `self.0` is live; `name` is borrowed from `self.0` and copied
        // immediately, while `value` is caller-owned and wrapped in `OwnedValue`.
        unsafe {
            v2!(duckdb_v2_logical_type_get_param(
                self.0,
                index as idx_t,
                &mut name,
                &mut value
            ))
        }?;
        let opt_name = if name.ptr.is_null() || name.len == 0 {
            None
        } else {
            // SAFETY: `name` is a valid borrowed view while `self` is alive.
            Some(unsafe { str_view_to_string(&name) })
        };
        Ok((opt_name, OwnedValue(value)))
    }
}

impl Drop for OwnedType {
    fn drop(&mut self) {
        if let Some(destroy) = api().duckdb_v2_logical_type_destroy {
            // SAFETY: the type is caller-owned and destroyed once on drop.
            unsafe { destroy(&mut self.0) };
        }
    }
}

/// A value we created or received ownership of, destroyed on drop.
pub struct OwnedValue(duckdb_v2_value_handle);

impl OwnedValue {
    /// Whether this value is SQL NULL.
    pub fn is_null(&self) -> Result<bool, String> {
        let mut null = false;
        // SAFETY: `self.0` is a live value we own.
        unsafe { v2!(duckdb_v2_value_is_null(self.0, &mut null)) }?;
        Ok(null)
    }

    /// Unwrap a `TYPE` parameter value into an owned [`OwnedType`].
    pub fn as_type(&self) -> Result<OwnedType, String> {
        let mut ty: duckdb_v2_logical_type_handle = ptr::null_mut();
        // SAFETY: `self.0` is live; the returned logical type is caller-owned.
        unsafe { v2!(duckdb_v2_value_get_type(self.0, &mut ty)) }?;
        Ok(OwnedType(ty))
    }

    /// Read a `UTINYINT` value (e.g. `DECIMAL` width or scale).
    pub fn as_utinyint(&self) -> Result<u8, String> {
        let mut out: u8 = 0;
        // SAFETY: `self.0` is live.
        unsafe { v2!(duckdb_v2_value_get_utinyint(self.0, &mut out)) }?;
        Ok(out)
    }

    /// Read a `BIGINT` value (e.g. `ARRAY` fixed size).
    pub fn as_bigint(&self) -> Result<i64, String> {
        let mut out: i64 = 0;
        // SAFETY: `self.0` is live.
        unsafe { v2!(duckdb_v2_value_get_bigint(self.0, &mut out)) }?;
        Ok(out)
    }

    /// Read a `VARCHAR` value (e.g. an `ENUM` dictionary entry).
    pub fn as_varchar(&self) -> Result<String, String> {
        let mut s = duckdb_v2_str {
            ptr: ptr::null(),
            len: 0,
        };
        // SAFETY: `self.0` is live; `s` is borrowed from `self.0` and copied now.
        unsafe { v2!(duckdb_v2_value_get_varchar(self.0, &mut s)) }?;
        Ok(unsafe { str_view_to_string(&s) })
    }
}

impl Drop for OwnedValue {
    fn drop(&mut self) {
        if let Some(destroy) = api().duckdb_v2_value_destroy {
            // SAFETY: the value is caller-owned and destroyed once on drop.
            unsafe { destroy(&mut self.0) };
        }
    }
}

/// Copies a borrowed `duckdb_v2_str` / `duckdb_v2_identifier_t` view into an
/// owned `String`.
///
/// # Safety
///
/// If `s.len > 0`, `s.ptr` must point to `s.len` readable bytes.
unsafe fn str_view_to_string(s: &duckdb_v2_str) -> String {
    if s.ptr.is_null() || s.len == 0 {
        return String::new();
    }
    // SAFETY: per this function's contract.
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr.cast::<u8>(), s.len as usize) };
    String::from_utf8_lossy(bytes).into_owned()
}

/// One parameter of a scalar or aggregate: its name, its SQL type, and whether
/// a caller may leave it out, in which case it arrives as NULL.
#[derive(Clone, Copy)]
pub struct Parameter {
    pub name: &'static str,
    pub ty: &'static str,
    pub optional: bool,
}

impl Parameter {
    pub const fn required(name: &'static str, ty: &'static str) -> Self {
        Self {
            name,
            ty,
            optional: false,
        }
    }

    pub const fn optional(name: &'static str, ty: &'static str) -> Self {
        Self {
            name,
            ty,
            optional: true,
        }
    }

    /// A required parameter accepting any DuckDB logical type (`ANY`), bound
    /// dynamically in the function's bind callback.
    pub const fn any(name: &'static str) -> Self {
        Self {
            name,
            ty: "ANY",
            optional: false,
        }
    }
}

/// Fills in a signature's parameters and return type, and a function's docs.
///
/// # Safety
///
/// `signature` and `docs_handle` are live handles borrowed from a function we
/// created and have not yet destroyed.
unsafe fn describe(
    registrar: &Registrar,
    signature: duckdb_v2_function_signature_handle,
    docs_handle: duckdb_v2_function_docs_handle,
    parameters: &[Parameter],
    returns: &str,
    docs: &Docs,
) -> Result<(), String> {
    // SAFETY (whole body): the handles are live per this function's contract,
    // every view points at a `&str` that outlives the call, and each type and
    // default value lives until the call that copies it returns.
    unsafe {
        for parameter in parameters {
            let ty = if parameter.ty == "ANY" {
                registrar.any_type()?
            } else {
                registrar.create_type(parameter.ty)?
            };
            let default = if parameter.optional {
                Some(registrar.null_value(&ty)?)
            } else {
                None
            };
            v2!(duckdb_v2_function_signature_add_parameter(
                signature,
                &view(parameter.name),
                ty.0,
                default.as_ref().map_or(ptr::null_mut(), |value| value.0),
                DUCKDB_V2_FUNCTION_PARAMETER_KIND_DUCKDB_V2_FUNCTION_PARAMETER_KIND_STANDARD,
            ))?;
        }
        let return_type = registrar.create_type(returns)?;
        v2!(duckdb_v2_function_signature_set_return_type(
            signature,
            return_type.0
        ))?;
        set_docs(docs_handle, docs)
    }
}

/// # Safety
///
/// `handle` is a live docs handle borrowed from a function we created.
unsafe fn set_docs(handle: duckdb_v2_function_docs_handle, docs: &Docs) -> Result<(), String> {
    // SAFETY: per this function's contract; the views are copied by each call.
    unsafe {
        v2!(duckdb_v2_function_docs_set_description(
            handle,
            &view(docs.description)
        ))?;
        v2!(duckdb_v2_function_docs_add_example(
            handle,
            ptr::null(),
            &view(docs.example)
        ))?;
        v2!(duckdb_v2_function_docs_add_category(
            handle,
            &view(docs.category)
        ))
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// SCALAR FUNCTIONS
// ═══════════════════════════════════════════════════════════════════════════════

/// A scalar function's body: read the arguments from `Call` and write its
/// result there. An `Err` is raised by DuckDB as the query's error.
pub type Exec = fn(&mut Call) -> Result<(), String>;

/// A scalar function to register.
///
/// `exec` reads and writes through [`Call`], whose readers and writers trust
/// that each argument and the result have the SQL types given here. Nothing at
/// run time checks the pairing, so calling a reader or writer for a type the
/// function was not registered with reads or writes memory of the wrong
/// layout.
pub struct ScalarFunction<'a> {
    pub name: &'a str,
    pub parameters: &'a [Parameter],
    pub returns: &'a str,
    pub docs: Docs<'a>,
    pub exec: Exec,
}

impl ScalarFunction<'_> {
    /// Creates, configures and registers the function on the extension, then
    /// destroys the handle, which the API requires after registration too.
    pub fn register(&self, registrar: &Registrar) -> Result<(), String> {
        let mut function: duckdb_v2_scalar_function_handle = ptr::null_mut();
        // SAFETY: the factory is live for the Registrar's life.
        unsafe {
            v2!(duckdb_v2_scalar_function_create(
                registrar.factory,
                &mut function
            ))
        }?;
        let result = self.configure_and_register(registrar, function);
        if let Some(destroy) = api().duckdb_v2_scalar_function_destroy {
            // SAFETY: `function` was created above and is ours to destroy.
            unsafe { destroy(&mut function) };
        }
        result.map_err(|e| format!("registering {}: {e}", self.name))
    }

    fn configure_and_register(
        &self,
        registrar: &Registrar,
        function: duckdb_v2_scalar_function_handle,
    ) -> Result<(), String> {
        // SAFETY (whole body): `function` is a live handle we created, and the
        // signature and docs handles are borrowed from it.
        unsafe {
            v2!(duckdb_v2_scalar_function_set_name(
                function,
                &view(self.name)
            ))?;
            let mut signature: duckdb_v2_function_signature_handle = ptr::null_mut();
            v2!(duckdb_v2_scalar_function_get_signature(
                function,
                &mut signature
            ))?;
            let mut docs: duckdb_v2_function_docs_handle = ptr::null_mut();
            v2!(duckdb_v2_scalar_function_get_docs(function, &mut docs))?;
            describe(
                registrar,
                signature,
                docs,
                self.parameters,
                self.returns,
                &self.docs,
            )?;

            // The user data carries this function's `Exec` to the shared
            // trampoline. DuckDB copies the opaque into a shared owner and calls
            // `drop_exec` when the last function referring to it is gone. If the
            // call fails it has not taken ownership, so the box is freed here.
            let exec_ptr = Box::into_raw(Box::new(self.exec));
            let mut opaque = duckdb_v2_opaque {
                ptr: exec_ptr.cast(),
                destroy: Some(drop_exec),
                equals: None,
            };
            if let Err(e) = v2!(duckdb_v2_scalar_function_set_user_data(
                function,
                &mut opaque
            )) {
                drop(Box::from_raw(exec_ptr));
                return Err(e);
            }
            v2!(duckdb_v2_scalar_function_set_exec_callback(
                function,
                Some(exec_trampoline)
            ))?;
            v2!(duckdb_v2_extension_register_scalar_function(
                registrar.extension,
                function
            ))
        }
    }
}

/// Frees the boxed `Exec` a function's user data points at.
unsafe extern "C" fn drop_exec(data: *mut c_void) {
    // SAFETY: `data` is the `Box<Exec>` leaked in `configure_and_register`, and
    // DuckDB calls this once. Nothing here should panic, but no unwind may cross
    // the boundary, so the body is guarded anyway.
    let _ = catch_unwind(|| drop(unsafe { Box::from_raw(data.cast::<Exec>()) }));
}

/// The exec callback every registered scalar shares: it finds the function's
/// `Exec` in the user data and runs it inside [`guard`].
unsafe extern "C" fn exec_trampoline(
    info: duckdb_v2_scalar_function_exec_info_handle,
    _context: duckdb_v2_context_handle,
    err: *mut duckdb_v2_error_info_handle,
) {
    // SAFETY: `err` is the slot DuckDB handed this callback.
    unsafe {
        run_callback(err, || {
            let mut data: *mut c_void = ptr::null_mut();
            // SAFETY: `info` is the live exec info DuckDB passed in.
            v2!(duckdb_v2_scalar_function_exec_get_user_data(
                info, &mut data
            ))?;
            if data.is_null() {
                return Err("finetype: the function has no exec callback attached".to_string());
            }
            // SAFETY: the user data is the `Box<Exec>` set at registration, and
            // it lives as long as the registered function.
            let exec = *data.cast::<Exec>();
            // SAFETY: `info` is live for this callback.
            let mut call = Call::new(info)?;
            exec(&mut call)
        });
    }
}

/// One invocation of a scalar function: its input rows and its result vector.
/// Valid only inside the exec callback.
///
/// The readers and writers trust the registered signature (see
/// [`ScalarFunction`]). The writers also assume the result vector is FLAT,
/// which is what DuckDB's expression executor hands a scalar function;
/// [`Call::new`] checks that once per call and refuses anything else.
pub struct Call {
    info: duckdb_v2_scalar_function_exec_info_handle,
    rows: usize,
    result: duckdb_v2_vector_handle,
}

impl Call {
    /// # Safety
    ///
    /// `info` is the live exec info of the current callback.
    unsafe fn new(info: duckdb_v2_scalar_function_exec_info_handle) -> Result<Self, String> {
        let mut rows: idx_t = 0;
        let mut result: duckdb_v2_vector_handle = ptr::null_mut();
        // SAFETY: `info` is live, per this function's contract.
        unsafe {
            v2!(duckdb_v2_scalar_function_exec_get_row_count(
                info, &mut rows
            ))?;
            v2!(duckdb_v2_scalar_function_exec_get_result(info, &mut result))?;
            let mut kind: DUCKDB_V2_VECTOR_TYPE = DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_OTHER;
            v2!(duckdb_v2_vector_get_vector_type(result, &mut kind))?;
            if kind != DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_FLAT {
                return Err(format!(
                    "finetype expected DuckDB to hand it a FLAT result vector, and got vector type {kind}"
                ));
            }
            // Sizing a STRUCT sizes its fields, so this covers every writer.
            v2!(duckdb_v2_vector_set_size(result, rows))?;
        }
        Ok(Self {
            info,
            rows: rows as usize,
            result,
        })
    }

    /// How many rows this call must produce.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Reads argument `col`, a VARCHAR, one entry per row, `None` for NULL.
    pub fn varchar_arg(&self, col: usize) -> Result<Vec<Option<String>>, String> {
        let mut vector: duckdb_v2_vector_handle = ptr::null_mut();
        // SAFETY: `info` is live for the callback, the argument vector is
        // borrowed from it and is VARCHAR by the registered signature, and it
        // holds `rows` rows.
        unsafe {
            v2!(duckdb_v2_scalar_function_exec_get_arg(
                self.info,
                col as idx_t,
                &mut vector
            ))?;
            read_varchars(vector, self.rows)
        }
    }

    /// The whole result, for a function that returns VARCHAR.
    pub fn result(&self) -> Output<'_> {
        Output {
            vector: self.result,
            offset: 0,
            _borrow: std::marker::PhantomData,
        }
    }

    /// Field `i` of a STRUCT result.
    pub fn struct_child(&self, i: usize) -> Result<Output<'_>, String> {
        // SAFETY: the result vector is live and a STRUCT by the registered
        // return type.
        let vector = unsafe { struct_child(self.result, i) }?;
        Ok(Output {
            vector,
            offset: 0,
            _borrow: std::marker::PhantomData,
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// VECTOR READING AND WRITING
// ═══════════════════════════════════════════════════════════════════════════════

/// Reads `rows` rows of a VARCHAR vector, `None` for NULL.
///
/// CONSTANT and DICTIONARY vectors are read through their selection vector; a
/// vector the view refuses (FSST, SEQUENCE, shredded) is flattened first. Text
/// that is not valid UTF-8 is read lossily; DuckDB does not store any.
///
/// # Safety
///
/// `vector` is a live VARCHAR vector holding at least `rows` rows.
pub unsafe fn read_varchars(
    vector: duckdb_v2_vector_handle,
    rows: usize,
) -> Result<Vec<Option<String>>, String> {
    let mut kind: DUCKDB_V2_VECTOR_TYPE = DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_OTHER;
    let mut v = duckdb_v2_vector_view {
        data: ptr::null(),
        validity: ptr::null(),
        sel: ptr::null(),
        count: 0,
    };
    // SAFETY (whole block): the vector is live per this function's contract and
    // the view's pointers stay valid until the chunk is destroyed, after this
    // function returns. `data` holds `duckdb_v2_bytes`; a physical index is
    // `sel[i]`, or `i` without a selection vector, and is within the vector
    // for every `i < rows`.
    unsafe {
        v2!(duckdb_v2_vector_get_vector_type(vector, &mut kind))?;
        if kind == DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_OTHER {
            v2!(duckdb_v2_vector_flatten(vector))?;
        }
        v2!(duckdb_v2_vector_get_view(vector, &mut v))?;
        let data = v.data.cast::<duckdb_v2_bytes>();
        let mut out = Vec::with_capacity(rows);
        for i in 0..rows {
            let idx = if v.sel.is_null() {
                i
            } else {
                *v.sel.add(i) as usize
            };
            let valid = v.validity.is_null() || (*v.validity.add(idx / 64) >> (idx % 64)) & 1 == 1;
            if valid {
                let bytes = decode_bytes(&*data.add(idx));
                out.push(Some(String::from_utf8_lossy(bytes).into_owned()));
            } else {
                out.push(None);
            }
        }
        Ok(out)
    }
}

/// Field `i` of a STRUCT, TUPLE, LIST, ARRAY, MAP, or UNION vector.
///
/// # Safety
///
/// `vector` is a live nested vector with more than `i` children.
pub unsafe fn struct_child(
    vector: duckdb_v2_vector_handle,
    i: usize,
) -> Result<duckdb_v2_vector_handle, String> {
    let mut child: duckdb_v2_vector_handle = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe { v2!(duckdb_v2_vector_get_child(vector, i as idx_t, &mut child)) }?;
    Ok(child)
}

/// Alias for [`struct_child`] when descending into any nested vector kind.
///
/// # Safety
///
/// `vector` is a live nested vector with more than `i` children.
pub unsafe fn vector_child(
    vector: duckdb_v2_vector_handle,
    i: usize,
) -> Result<duckdb_v2_vector_handle, String> {
    // SAFETY: per this function's contract.
    unsafe { struct_child(vector, i) }
}

/// The storage representation of `vector` (`FLAT`, `CONSTANT`, `DICTIONARY`, or
/// `OTHER`).
///
/// # Safety
///
/// `vector` is a live vector handle.
pub unsafe fn vector_type(
    vector: duckdb_v2_vector_handle,
) -> Result<DUCKDB_V2_VECTOR_TYPE, String> {
    let mut kind: DUCKDB_V2_VECTOR_TYPE = DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_OTHER;
    // SAFETY: per this function's contract.
    unsafe { v2!(duckdb_v2_vector_get_vector_type(vector, &mut kind)) }?;
    Ok(kind)
}

/// Flattens `vector` in place when it is not already `FLAT`.
///
/// # Safety
///
/// `vector` is a live vector handle.
pub unsafe fn flatten_if_needed(vector: duckdb_v2_vector_handle) -> Result<(), String> {
    // SAFETY: per this function's contract.
    if unsafe { vector_type(vector)? } != DUCKDB_V2_VECTOR_TYPE_DUCKDB_V2_VECTOR_TYPE_FLAT {
        unsafe { v2!(duckdb_v2_vector_flatten(vector)) }?;
    }
    Ok(())
}

/// Flattens `vector` if needed and returns its `duckdb_v2_vector_view`.
///
/// Because the vector is guaranteed `FLAT` before reading the view, `view.sel`
/// is NULL and logical row indices address `view.data` and `view.validity`
/// directly. Do not call on `VARIANT` or `GEOMETRY` vectors, which have no
/// committed view layout in DuckDB 2.0.1.
///
/// # Safety
///
/// `vector` is a live vector of a type with a committed view layout.
pub unsafe fn vector_view(
    vector: duckdb_v2_vector_handle,
) -> Result<duckdb_v2_vector_view, String> {
    // SAFETY: per this function's contract.
    unsafe { flatten_if_needed(vector) }?;
    let mut v = duckdb_v2_vector_view {
        data: ptr::null(),
        validity: ptr::null(),
        sel: ptr::null(),
        count: 0,
    };
    // SAFETY: `vector` is live and now FLAT.
    unsafe { v2!(duckdb_v2_vector_get_view(vector, &mut v)) }?;
    Ok(v)
}

/// Checks whether logical row `row` of `vector` is NULL using
/// `duckdb_v2_vector_get_value`, the safe fallback path for types without a
/// committed view layout (`VARIANT` and `GEOMETRY`).
///
/// # Safety
///
/// `vector` is a live vector and `row` is in bounds of `vector_get_size`.
pub unsafe fn vector_value_is_null(
    vector: duckdb_v2_vector_handle,
    row: usize,
) -> Result<bool, String> {
    let mut val: duckdb_v2_value_handle = ptr::null_mut();
    // SAFETY: per this function's contract; `OwnedValue` destroys `val` on drop.
    unsafe { v2!(duckdb_v2_vector_get_value(vector, row as idx_t, &mut val)) }?;
    let owned = OwnedValue(val);
    owned.is_null()
}

/// Decodes raw DuckDB `BIGNUM` storage bytes into `(big_endian_magnitude, is_negative)`.
pub fn bignum_decode(raw: &[u8]) -> Result<(Vec<u8>, bool), String> {
    let mut len: idx_t = 0;
    let mut is_negative = false;
    // SAFETY: `out_data = NULL` queries the exact magnitude byte length.
    unsafe {
        v2!(duckdb_v2_bignum_decode(
            raw.as_ptr(),
            raw.len() as idx_t,
            ptr::null_mut(),
            0,
            &mut len,
            &mut is_negative
        ))
    }?;
    let mag_len = len as usize;
    let mut out = vec![0u8; mag_len];
    let mut written: idx_t = 0;
    // SAFETY: `out` has capacity `mag_len` bytes.
    unsafe {
        v2!(duckdb_v2_bignum_decode(
            raw.as_ptr(),
            raw.len() as idx_t,
            out.as_mut_ptr(),
            out.len() as idx_t,
            &mut written,
            &mut is_negative
        ))
    }?;
    out.truncate(written as usize);
    Ok((out, is_negative))
}

/// Exposes [`decode_bytes`] to sibling modules reading `VARCHAR` or `BIGNUM`
/// cells from a `duckdb_v2_vector_view`.
///
/// # Safety
///
/// Same as [`decode_bytes`]: for out-of-line values, the backing arena must
/// outlive the returned slice.
pub unsafe fn decode_bytes_slice(b: &duckdb_v2_bytes) -> &[u8] {
    // SAFETY: per this function's contract.
    unsafe { decode_bytes(b) }
}

/// Returns whether `row` is non-null in a `duckdb_v2_vector_view`'s validity
/// bitmask (`NULL` validity means every row is valid).
///
/// # Safety
///
/// If `validity` is non-null, it must cover at least `row + 1` bits.
pub unsafe fn is_valid_row(validity: *const u64, row: usize) -> bool {
    validity.is_null() || (unsafe { *validity.add(row / 64) } >> (row % 64)) & 1 == 1
}

/// A writable result vector, or one field of a STRUCT result. Several may be
/// live at once, one per field of a STRUCT. Row `row` of an
/// `Output` is row `offset + row` of the vector, which is how an aggregate's
/// finalize is told where to write.
///
/// Each writer trusts that the vector has the type it writes: `set_varchar`
/// is for VARCHAR, `set_bool` for BOOLEAN, `set_double` for DOUBLE.
pub struct Output<'a> {
    vector: duckdb_v2_vector_handle,
    offset: usize,
    _borrow: std::marker::PhantomData<&'a ()>,
}

impl Output<'_> {
    /// # Safety
    ///
    /// `vector` is a live, writable FLAT vector with room for every row
    /// written at `offset + row`, and it outlives the `Output`.
    pub unsafe fn at(vector: duckdb_v2_vector_handle, offset: usize) -> Self {
        Self {
            vector,
            offset,
            _borrow: std::marker::PhantomData,
        }
    }

    /// Writes `text` into a VARCHAR row. A string longer than the inline limit
    /// is copied into the vector's arena.
    pub fn set_varchar(&mut self, row: usize, text: &str) -> Result<(), String> {
        // SAFETY (whole block): the vector is live and VARCHAR per the type's
        // contract; the arena allocation is `text.len()` bytes and lives as
        // long as the vector; the row is in bounds per `at`'s contract.
        unsafe {
            let mut heap: *mut u8 = ptr::null_mut();
            if text.len() > DUCKDB_V2_BYTES_INLINE_LENGTH as usize {
                let mut arena: duckdb_v2_arena_handle = ptr::null_mut();
                v2!(duckdb_v2_vector_get_arena(self.vector, &mut arena))?;
                v2!(duckdb_v2_arena_allocate(
                    arena,
                    text.len() as idx_t,
                    &mut heap
                ))?;
            }
            let value = encode_bytes(text.as_bytes(), |_| heap)?;
            let data = data_mutable(self.vector)?.cast::<duckdb_v2_bytes>();
            *data.add(self.offset + row) = value;
        }
        Ok(())
    }

    /// Writes a VARCHAR row, or NULL for `None`.
    pub fn set_varchar_or_null(&mut self, row: usize, text: Option<&str>) -> Result<(), String> {
        match text {
            Some(text) => self.set_varchar(row, text),
            None => self.set_null(row),
        }
    }

    /// Writes a BOOLEAN row.
    pub fn set_bool(&mut self, row: usize, value: bool) -> Result<(), String> {
        // SAFETY: the vector is live and BOOLEAN; the row is in bounds.
        unsafe {
            let data = data_mutable(self.vector)?.cast::<bool>();
            *data.add(self.offset + row) = value;
        }
        Ok(())
    }

    /// Writes a DOUBLE row.
    pub fn set_double(&mut self, row: usize, value: f64) -> Result<(), String> {
        // SAFETY: the vector is live and DOUBLE; the row is in bounds.
        unsafe {
            let data = data_mutable(self.vector)?.cast::<f64>();
            *data.add(self.offset + row) = value;
        }
        Ok(())
    }

    /// Marks a row NULL.
    pub fn set_null(&mut self, row: usize) -> Result<(), String> {
        // SAFETY: the vector is live; the row is in bounds.
        unsafe {
            v2!(duckdb_v2_vector_set_null(
                self.vector,
                (self.offset + row) as idx_t
            ))
        }
    }
}

/// # Safety
///
/// `vector` is a live FLAT or CONSTANT vector.
unsafe fn data_mutable(vector: duckdb_v2_vector_handle) -> Result<*mut c_void, String> {
    let mut data: *mut c_void = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe { v2!(duckdb_v2_vector_get_data_mutable(vector, &mut data)) }?;
    Ok(data)
}

/// Encodes `s` as DuckDB's 16-byte string storage: inline up to
/// `DUCKDB_V2_BYTES_INLINE_LENGTH` bytes, zero-padded; otherwise copied to the
/// buffer `arena(s.len())` returns, with the first four bytes as the prefix.
/// Fails for a string longer than `u32::MAX` bytes, which the storage cannot
/// express.
///
/// # Safety
///
/// For a value longer than the inline limit, `arena` returns a pointer to at
/// least `s.len()` writable bytes, which must outlive every read of the result.
unsafe fn encode_bytes(
    s: &[u8],
    arena: impl FnOnce(usize) -> *mut u8,
) -> Result<duckdb_v2_bytes, String> {
    let length = u32::try_from(s.len()).map_err(|_| "a string longer than 4 GiB".to_string())?;
    // SAFETY: all-zero is a valid `bytes`: an empty inline value. Inline
    // values must be zero-padded, because DuckDB compares all 16 bytes.
    let mut b: duckdb_v2_bytes = unsafe { std::mem::zeroed() };
    if s.len() <= DUCKDB_V2_BYTES_INLINE_LENGTH as usize {
        let mut inlined = [0 as core::ffi::c_char; 12];
        for (slot, byte) in inlined.iter_mut().zip(s) {
            *slot = *byte as core::ffi::c_char;
        }
        b.value.inlined = duckdb_v2_bytes__bindgen_ty_1__bindgen_ty_2 { length, inlined };
    } else {
        let heap = arena(s.len());
        // SAFETY: the caller guarantees `heap` holds `s.len()` bytes.
        unsafe { ptr::copy_nonoverlapping(s.as_ptr(), heap, s.len()) };
        let mut prefix = [0 as core::ffi::c_char; 4];
        for (slot, byte) in prefix.iter_mut().zip(s) {
            *slot = *byte as core::ffi::c_char;
        }
        b.value.pointer = duckdb_v2_bytes__bindgen_ty_1__bindgen_ty_1 {
            length,
            prefix,
            ptr: heap.cast(),
        };
    }
    Ok(b)
}

/// The bytes a 16-byte string value holds.
///
/// # Safety
///
/// A value longer than the inline limit points at `length` live bytes, which
/// outlive the returned slice.
unsafe fn decode_bytes(b: &duckdb_v2_bytes) -> &[u8] {
    // SAFETY: both union arms start with the length.
    let length = unsafe { b.value.inlined.length } as usize;
    if length <= DUCKDB_V2_BYTES_INLINE_LENGTH as usize {
        // SAFETY: a short value is stored inline, in the value itself.
        let inlined = unsafe { &b.value.inlined.inlined };
        // SAFETY: `c_char` and `u8` have the same layout.
        unsafe { std::slice::from_raw_parts(inlined.as_ptr().cast::<u8>(), length) }
    } else {
        // SAFETY: per this function's contract.
        unsafe { std::slice::from_raw_parts(b.value.pointer.ptr.cast::<u8>(), length) }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// AGGREGATE FUNCTIONS
// ═══════════════════════════════════════════════════════════════════════════════

/// The callbacks DuckDB drives an aggregate through, as the v2 API types them.
#[derive(Clone, Copy)]
pub struct AggregateCallbacks {
    pub bind: Option<
        unsafe extern "C" fn(
            duckdb_v2_function_bind_info_handle,
            duckdb_v2_aggregate_function_bind_info_handle,
            duckdb_v2_context_handle,
            *mut duckdb_v2_error_info_handle,
        ),
    >,
    pub size: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_size_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
    pub init: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_init_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
    pub update: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_update_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
    pub combine: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_combine_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
    pub finalize: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_finalize_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
    pub destroy: unsafe extern "C" fn(
        duckdb_v2_aggregate_function_destroy_info_handle,
        *mut duckdb_v2_error_info_handle,
    ),
}

/// An aggregate function to register.
///
/// The v2 API has one signature per aggregate name: registering a second
/// function under a name it already holds fails. An aggregate that takes an
/// argument some callers leave out therefore declares it
/// [`Parameter::optional`], and its `update` receives a NULL vector for it.
pub struct AggregateFunction<'a> {
    pub name: &'a str,
    pub parameters: &'a [Parameter],
    pub returns: &'a str,
    pub docs: Docs<'a>,
    /// Deliver a row to `update` even when one of its arguments is NULL.
    /// Without it DuckDB drops any row where ANY argument is NULL.
    pub receives_nulls: bool,
    pub callbacks: AggregateCallbacks,
}

impl AggregateFunction<'_> {
    /// Creates, configures and registers the aggregate, then destroys the
    /// handle, which the API requires after registration too.
    pub fn register(&self, registrar: &Registrar) -> Result<(), String> {
        let mut function: duckdb_v2_aggregate_function_handle = ptr::null_mut();
        // SAFETY: the factory is live for the Registrar's life.
        unsafe {
            v2!(duckdb_v2_aggregate_function_create(
                registrar.factory,
                &mut function
            ))
        }?;
        let result = self.configure_and_register(registrar, function);
        if let Some(destroy) = api().duckdb_v2_aggregate_function_destroy {
            // SAFETY: `function` was created above and is ours to destroy.
            unsafe { destroy(&mut function) };
        }
        result.map_err(|e| format!("registering {}: {e}", self.name))
    }

    fn configure_and_register(
        &self,
        registrar: &Registrar,
        function: duckdb_v2_aggregate_function_handle,
    ) -> Result<(), String> {
        // SAFETY (whole body): `function` is a live handle we created, and the
        // signature and docs handles are borrowed from it.
        unsafe {
            v2!(duckdb_v2_aggregate_function_set_name(
                function,
                &view(self.name)
            ))?;
            let mut signature: duckdb_v2_function_signature_handle = ptr::null_mut();
            v2!(duckdb_v2_aggregate_function_get_signature(
                function,
                &mut signature
            ))?;
            let mut docs: duckdb_v2_function_docs_handle = ptr::null_mut();
            v2!(duckdb_v2_aggregate_function_get_docs(function, &mut docs))?;
            describe(
                registrar,
                signature,
                docs,
                self.parameters,
                self.returns,
                &self.docs,
            )?;
            if self.receives_nulls {
                v2!(duckdb_v2_aggregate_function_set_property(
                    function,
                    DUCKDB_V2_FUNCTION_PROPERTY_KEY_DUCKDB_V2_FUNCTION_PROPERTY_NULL_HANDLING,
                    DUCKDB_V2_FUNCTION_PROPERTY_VALUE_DUCKDB_V2_FUNCTION_PROPERTY_NULL_HANDLING_SPECIAL,
                ))?;
            }
            let callbacks = &self.callbacks;
            if let Some(bind) = callbacks.bind {
                v2!(duckdb_v2_aggregate_function_set_bind_callback(
                    function,
                    Some(bind)
                ))?;
            }
            v2!(duckdb_v2_aggregate_function_set_size_callback(
                function,
                Some(callbacks.size)
            ))?;
            v2!(duckdb_v2_aggregate_function_set_init_callback(
                function,
                Some(callbacks.init)
            ))?;
            v2!(duckdb_v2_aggregate_function_set_update_callback(
                function,
                Some(callbacks.update)
            ))?;
            v2!(duckdb_v2_aggregate_function_set_combine_callback(
                function,
                Some(callbacks.combine)
            ))?;
            v2!(duckdb_v2_aggregate_function_set_finalize_callback(
                function,
                Some(callbacks.finalize)
            ))?;
            v2!(duckdb_v2_aggregate_function_set_destroy_callback(
                function,
                Some(callbacks.destroy)
            ))?;
            v2!(duckdb_v2_extension_register_aggregate_function(
                registrar.extension,
                function
            ))
        }
    }
}

/// A borrowed array of aggregate state pointers, one per row or per state.
///
/// # Safety (of construction)
///
/// The array holds `len` pointers, each to a state of the size the aggregate's
/// size callback reported, and stays valid for the callback that received it.
pub struct States<S> {
    ptr: *mut *mut c_void,
    len: usize,
    _state: std::marker::PhantomData<*mut S>,
}

impl<S> States<S> {
    fn new(ptr: *mut *mut c_void, len: idx_t) -> Self {
        Self {
            ptr,
            len: len as usize,
            _state: std::marker::PhantomData,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// The `i`th state pointer. NULL is possible only if DuckDB passed one.
    ///
    /// # Panics
    ///
    /// If `i` is out of bounds.
    pub fn get(&self, i: usize) -> *mut S {
        assert!(i < self.len, "aggregate state index out of bounds");
        // SAFETY: the array holds `len` pointers, per the type's contract.
        unsafe { (*self.ptr.add(i)).cast::<S>() }
    }
}

/// Frees a `Box<T>` stored inside a `duckdb_v2_opaque`.
unsafe extern "C" fn drop_boxed<T>(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` came from `Box::into_raw(Box<T>)` and DuckDB calls this once.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        drop(unsafe { Box::from_raw(data.cast::<T>()) });
    }));
}

/// Bind-time context for an aggregate function. Valid only inside the bind
/// callback.
pub struct BindInfo {
    info: duckdb_v2_function_bind_info_handle,
}

impl BindInfo {
    /// # Safety
    ///
    /// `info` is the live bind info DuckDB passed to the bind callback.
    pub unsafe fn new(info: duckdb_v2_function_bind_info_handle) -> Self {
        Self { info }
    }

    /// Owned logical type of argument `index`.
    pub fn arg_type(&self, index: usize) -> Result<OwnedType, String> {
        let mut ty: duckdb_v2_logical_type_handle = ptr::null_mut();
        // SAFETY: `self.info` is live; the returned type is caller-owned.
        unsafe {
            v2!(duckdb_v2_function_bind_get_arg_type(
                self.info,
                index as idx_t,
                &mut ty
            ))
        }?;
        Ok(OwnedType(ty))
    }

    /// Attaches immutable bind data owned by DuckDB until the bound function
    /// plan is destroyed.
    pub fn set_bind_data<T: 'static>(&self, data: Box<T>) -> Result<(), String> {
        let raw = Box::into_raw(data);
        let mut opaque = duckdb_v2_opaque {
            ptr: raw.cast(),
            destroy: Some(drop_boxed::<T>),
            equals: None,
        };
        // SAFETY: `self.info` is live; if the call fails DuckDB has not taken
        // ownership, so we reclaim and drop `raw`.
        if let Err(e) = unsafe {
            v2!(duckdb_v2_function_bind_set_bind_data(
                self.info,
                &mut opaque
            ))
        } {
            unsafe { drop(Box::from_raw(raw)) };
            return Err(e);
        }
        Ok(())
    }
}

/// Reports the size of one aggregate state.
///
/// # Safety
///
/// `info` is the live size info of the current callback.
pub unsafe fn set_state_size<S>(
    info: duckdb_v2_aggregate_function_size_info_handle,
) -> Result<(), String> {
    // SAFETY: per this function's contract.
    unsafe {
        v2!(duckdb_v2_aggregate_function_size_set_state_size(
            info,
            std::mem::size_of::<S>() as idx_t
        ))
    }
}

/// The states an init callback must initialise.
///
/// # Safety
///
/// `info` is the live init info of the current callback, and `S` is the state
/// type whose size the size callback reported.
pub unsafe fn init_states<S>(
    info: duckdb_v2_aggregate_function_init_info_handle,
) -> Result<States<S>, String> {
    let mut count: idx_t = 0;
    let mut states: *mut *mut c_void = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe {
        v2!(duckdb_v2_aggregate_function_init_get_state_count(
            info, &mut count
        ))?;
        v2!(duckdb_v2_aggregate_function_init_get_states(
            info,
            &mut states
        ))?;
    }
    Ok(States::new(states, count))
}

/// One batch of input rows for an aggregate: row `i` of every argument belongs
/// to state `i`, and different rows may share a state.
pub struct Update<S> {
    info: duckdb_v2_aggregate_function_update_info_handle,
    pub states: States<S>,
}

impl<S> Update<S> {
    /// # Safety
    ///
    /// `info` is the live update info of the current callback, and `S` is the
    /// state type whose size the size callback reported.
    pub unsafe fn new(
        info: duckdb_v2_aggregate_function_update_info_handle,
    ) -> Result<Self, String> {
        let mut rows: idx_t = 0;
        let mut states: *mut *mut c_void = ptr::null_mut();
        // SAFETY: per this function's contract.
        unsafe {
            v2!(duckdb_v2_aggregate_function_update_get_row_count(
                info, &mut rows
            ))?;
            v2!(duckdb_v2_aggregate_function_update_get_states(
                info,
                &mut states
            ))?;
        }
        Ok(Self {
            info,
            states: States::new(states, rows),
        })
    }

    /// How many argument vectors the batch carries.
    pub fn arg_count(&self) -> Result<usize, String> {
        let mut fixed: idx_t = 0;
        // SAFETY: `info` is live for the callback; the unused out-parameters
        // may be NULL.
        unsafe {
            v2!(duckdb_v2_aggregate_function_update_get_arg_count(
                self.info,
                &mut fixed,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut()
            ))?;
        }
        Ok(fixed as usize)
    }

    /// Returns the raw vector handle for argument `col`.
    pub fn arg_vector(&self, col: usize) -> Result<duckdb_v2_vector_handle, String> {
        let mut vector: duckdb_v2_vector_handle = ptr::null_mut();
        // SAFETY: `info` is live for the callback; the vector is borrowed from it.
        unsafe {
            v2!(duckdb_v2_aggregate_function_update_get_arg(
                self.info,
                col as idx_t,
                &mut vector
            ))
        }?;
        Ok(vector)
    }

    /// Retrieves the bind data attached during `bind`, or NULL if none was set.
    pub fn bind_data<T>(&self) -> Result<*const T, String> {
        let mut data: *mut c_void = ptr::null_mut();
        // SAFETY: `info` is live for the callback.
        unsafe {
            v2!(duckdb_v2_aggregate_function_update_get_bind_data(
                self.info, &mut data
            ))
        }?;
        Ok(data.cast::<T>())
    }

    /// Reads argument `col`, a VARCHAR, one entry per row, `None` for NULL.
    pub fn varchar_arg(&self, col: usize) -> Result<Vec<Option<String>>, String> {
        let vector = self.arg_vector(col)?;
        // SAFETY: the vector is VARCHAR by the registered signature and holds
        // one row per state pointer.
        unsafe { read_varchars(vector, self.states.len()) }
    }
}

/// Retrieves the bind data attached during `bind` inside `combine`.
///
/// # Safety
///
/// `info` is the live combine info of the current callback, and `T` matches the
/// type stored via [`BindInfo::set_bind_data`].
pub unsafe fn combine_bind_data<T>(
    info: duckdb_v2_aggregate_function_combine_info_handle,
) -> Result<*const T, String> {
    let mut data: *mut c_void = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe {
        v2!(duckdb_v2_aggregate_function_combine_get_bind_data(
            info, &mut data
        ))
    }?;
    Ok(data.cast::<T>())
}

/// The source and target states a combine callback must merge, pairwise.
///
/// # Safety
///
/// `info` is the live combine info of the current callback, and `S` is the
/// state type whose size the size callback reported.
pub unsafe fn combine_states<S>(
    info: duckdb_v2_aggregate_function_combine_info_handle,
) -> Result<(States<S>, States<S>), String> {
    let mut count: idx_t = 0;
    let mut sources: *mut *mut c_void = ptr::null_mut();
    let mut targets: *mut *mut c_void = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe {
        v2!(duckdb_v2_aggregate_function_combine_get_state_count(
            info, &mut count
        ))?;
        v2!(duckdb_v2_aggregate_function_combine_get_sources(
            info,
            &mut sources
        ))?;
        v2!(duckdb_v2_aggregate_function_combine_get_targets(
            info,
            &mut targets
        ))?;
    }
    Ok((States::new(sources, count), States::new(targets, count)))
}

/// The states a finalize callback must write out, the result vector, and the
/// row offset state 0 is written at.
pub struct Finalize<S> {
    info: duckdb_v2_aggregate_function_finalize_info_handle,
    pub states: States<S>,
    pub result: duckdb_v2_vector_handle,
    pub offset: usize,
}

impl<S> Finalize<S> {
    /// # Safety
    ///
    /// `info` is the live finalize info of the current callback, and `S` is
    /// the state type whose size the size callback reported.
    pub unsafe fn new(
        info: duckdb_v2_aggregate_function_finalize_info_handle,
    ) -> Result<Self, String> {
        let mut count: idx_t = 0;
        let mut states: *mut *mut c_void = ptr::null_mut();
        let mut offset: idx_t = 0;
        let mut result: duckdb_v2_vector_handle = ptr::null_mut();
        // SAFETY: per this function's contract.
        unsafe {
            v2!(duckdb_v2_aggregate_function_finalize_get_state_count(
                info, &mut count
            ))?;
            v2!(duckdb_v2_aggregate_function_finalize_get_states(
                info,
                &mut states
            ))?;
            v2!(duckdb_v2_aggregate_function_finalize_get_result_offset(
                info,
                &mut offset
            ))?;
            v2!(duckdb_v2_aggregate_function_finalize_get_result(
                info,
                &mut result
            ))?;
        }
        Ok(Self {
            info,
            states: States::new(states, count),
            result,
            offset: offset as usize,
        })
    }

    /// Retrieves the bind data attached during `bind`, or NULL if none was set.
    pub fn bind_data<T>(&self) -> Result<*const T, String> {
        let mut data: *mut c_void = ptr::null_mut();
        // SAFETY: `self.info` is live for the callback.
        unsafe {
            v2!(duckdb_v2_aggregate_function_finalize_get_bind_data(
                self.info, &mut data
            ))
        }?;
        Ok(data.cast::<T>())
    }

    /// The result vector itself, for an aggregate that returns VARCHAR.
    pub fn output(&self) -> Output<'_> {
        // SAFETY: DuckDB hands finalize a writable result vector with room for
        // `offset + state_count` rows.
        unsafe { Output::at(self.result, self.offset) }
    }

    /// Field `i` of a STRUCT result.
    pub fn struct_child(&self, i: usize) -> Result<Output<'_>, String> {
        // SAFETY: the result is live and a STRUCT by the registered return
        // type; its fields have room for the same rows it does.
        unsafe {
            let child = struct_child(self.result, i)?;
            Ok(Output::at(child, self.offset))
        }
    }
}

/// The states a destroy callback must release.
///
/// # Safety
///
/// `info` is the live destroy info of the current callback, and `S` is the
/// state type whose size the size callback reported.
pub unsafe fn destroy_states<S>(
    info: duckdb_v2_aggregate_function_destroy_info_handle,
) -> Result<States<S>, String> {
    let mut count: idx_t = 0;
    let mut states: *mut *mut c_void = ptr::null_mut();
    // SAFETY: per this function's contract.
    unsafe {
        v2!(duckdb_v2_aggregate_function_destroy_get_state_count(
            info, &mut count
        ))?;
        v2!(duckdb_v2_aggregate_function_destroy_get_states(
            info,
            &mut states
        ))?;
    }
    Ok(States::new(states, count))
}

// ═══════════════════════════════════════════════════════════════════════════════
// TABLE MACROS
// ═══════════════════════════════════════════════════════════════════════════════

/// A table macro to register: a `SELECT` whose text refers to its parameters
/// by name. Registered through the API it is a built-in entry, present on a
/// read-only database and never written to the database file.
pub struct TableMacro<'a> {
    pub name: &'a str,
    /// Parameter names. A macro's parameters are untyped.
    pub parameters: &'a [&'a str],
    /// One `SELECT` query, with no trailing semicolon.
    pub body: &'a str,
    pub docs: Docs<'a>,
}

impl TableMacro<'_> {
    /// Creates, configures and registers the macro, then destroys the handle,
    /// which the API requires after registration too.
    pub fn register(&self, registrar: &Registrar) -> Result<(), String> {
        let mut function: duckdb_v2_macro_function_handle = ptr::null_mut();
        // SAFETY: the factory is live for the Registrar's life.
        unsafe {
            v2!(duckdb_v2_macro_function_create(
                registrar.factory,
                DUCKDB_V2_MACRO_FUNCTION_TYPE_DUCKDB_V2_MACRO_FUNCTION_TYPE_TABLE,
                &mut function
            ))
        }?;
        let result = self.configure_and_register(registrar, function);
        if let Some(destroy) = api().duckdb_v2_macro_function_destroy {
            // SAFETY: `function` was created above and is ours to destroy.
            unsafe { destroy(&mut function) };
        }
        result.map_err(|e| format!("registering {}: {e}", self.name))
    }

    fn configure_and_register(
        &self,
        registrar: &Registrar,
        function: duckdb_v2_macro_function_handle,
    ) -> Result<(), String> {
        // SAFETY (whole body): `function` is a live handle we created, the
        // signature and docs handles are borrowed from it, and every view
        // points at a `&str` that outlives the call.
        unsafe {
            v2!(duckdb_v2_macro_function_set_name(
                function,
                &view(self.name)
            ))?;
            v2!(duckdb_v2_macro_function_set_body(
                function,
                &view(self.body)
            ))?;
            let mut signature: duckdb_v2_function_signature_handle = ptr::null_mut();
            v2!(duckdb_v2_macro_function_get_signature(
                function,
                &mut signature
            ))?;
            for name in self.parameters {
                let ty = registrar.any_type()?;
                v2!(duckdb_v2_function_signature_add_parameter(
                    signature,
                    &view(name),
                    ty.0,
                    ptr::null_mut(),
                    DUCKDB_V2_FUNCTION_PARAMETER_KIND_DUCKDB_V2_FUNCTION_PARAMETER_KIND_STANDARD,
                ))?;
            }
            let mut docs: duckdb_v2_function_docs_handle = ptr::null_mut();
            v2!(duckdb_v2_macro_function_get_docs(function, &mut docs))?;
            set_docs(docs, &self.docs)?;
            v2!(duckdb_v2_extension_register_macro_function(
                registrar.extension,
                function
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twelve_bytes_are_stored_inline() {
        // SAFETY: an inline value never touches the arena, and decode reads the
        // value just encoded.
        let b = unsafe { encode_bytes(b"abcdefghijkl", |_| panic!("arena used")) }.unwrap();
        assert_eq!(unsafe { decode_bytes(&b) }, b"abcdefghijkl");
    }

    #[test]
    fn a_short_inline_value_is_zero_padded_to_sixteen_bytes() {
        // SAFETY: an inline value never touches the arena.
        let b = unsafe { encode_bytes(b"abc", |_| panic!("arena used")) }.unwrap();
        // SAFETY: `duckdb_v2_bytes` is 16 bytes of plain data, all initialised.
        let raw: [u8; 16] = unsafe { std::mem::transmute(b) };
        assert_eq!(&raw[..4], 3u32.to_ne_bytes());
        assert_eq!(&raw[4..7], b"abc");
        // DuckDB compares all 16 bytes, so everything after the text is zero.
        assert_eq!(&raw[7..], [0u8; 9]);
    }

    #[test]
    fn thirteen_bytes_go_to_the_arena() {
        let mut arena = vec![0u8; 13];
        let mut calls = Vec::new();
        // SAFETY: `arena` holds 13 bytes and outlives `b`.
        let b = unsafe {
            encode_bytes(b"abcdefghijklm", |len| {
                calls.push(len);
                arena.as_mut_ptr()
            })
        }
        .unwrap();
        assert_eq!(calls, [13]);
        // SAFETY: `b` points into `arena`, which is still alive.
        assert_eq!(unsafe { decode_bytes(&b) }, b"abcdefghijklm");
        // SAFETY: a 13-byte value is stored in the pointer form.
        let prefix = unsafe { b.value.pointer.prefix };
        assert_eq!(prefix.map(|c| c as u8), *b"abcd");
    }

    #[test]
    fn multibyte_text_round_trips() {
        let text = "한국어 텍스트 🙂".as_bytes();
        let mut arena = vec![0u8; text.len()];
        // SAFETY: `arena` holds `text.len()` bytes and outlives `b`.
        let b = unsafe { encode_bytes(text, |_| arena.as_mut_ptr()) }.unwrap();
        // SAFETY: `b` points into `arena`, which is still alive.
        assert_eq!(unsafe { decode_bytes(&b) }, text);
    }

    #[test]
    fn a_panic_becomes_an_error() {
        let result = guard(|| -> Result<(), String> { panic!("boom") });
        let err = result.unwrap_err();
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn any_parameter_is_required_any() {
        let p = Parameter::any("col");
        assert_eq!(p.name, "col");
        assert_eq!(p.ty, "ANY");
        assert!(!p.optional);
    }

    #[test]
    fn is_valid_row_reads_bitmask_across_words() {
        assert!(unsafe { is_valid_row(ptr::null(), 0) });
        assert!(unsafe { is_valid_row(ptr::null(), 1024) });
        // Word 0: bit 0 = 1, bit 63 = 0; Word 1: bit 0 (row 64) = 0, bit 1 (row 65) = 1.
        let mask: [u64; 2] = [1u64, 1u64 << 1];
        assert!(unsafe { is_valid_row(mask.as_ptr(), 0) });
        assert!(!unsafe { is_valid_row(mask.as_ptr(), 1) });
        assert!(!unsafe { is_valid_row(mask.as_ptr(), 63) });
        assert!(!unsafe { is_valid_row(mask.as_ptr(), 64) });
        assert!(unsafe { is_valid_row(mask.as_ptr(), 65) });
    }
}

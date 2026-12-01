use std::cell::RefCell;

use anyhow::Result;
use crimson_hle::modules::ffx;
use crimson_loader::{BindReport, ImportResolver, LoadedImage, Resolution, UnimplementedPolicy};
use crimson_pe::ImportSymbol;

fn is_dispatch(dll: &str, symbol: &ImportSymbol) -> bool {
    dll.eq_ignore_ascii_case(ffx::LOADER)
        && matches!(symbol, ImportSymbol::Name { name, .. } if name == ffx::SYMBOL)
}

pub(super) fn report_registration(dlls: &[(String, LoadedImage)]) {
    if !ffx::ffx_size_trace_enabled() {
        return;
    }
    let loader_mapped = dlls
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case(ffx::LOADER));
    let original = ffx::original_dispatch_address();
    let reason = if original.is_some() {
        "registered"
    } else if loader_mapped {
        "export_missing"
    } else {
        "loader_not_mapped"
    };
    tracing::info!(
        pid = std::process::id(), dll = ffx::LOADER, symbol = ffx::SYMBOL, loader_mapped,
        original_registered = original.is_some(), original_target = ?original,
        wrapper_target = ?ffx::dispatch_address(), reason, "FidelityFX dispatch registration"
    );
}

/// Passively observes exactly the resolution returned to the binder.
struct Observer<'a> {
    inner: &'a dyn ImportResolver,
    dispatch: RefCell<Vec<Resolution>>,
}

impl ImportResolver for Observer<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let actual = self.inner.resolve(dll, symbol);
        if is_dispatch(dll, symbol) {
            self.dispatch.borrow_mut().push(actual);
        }
        actual
    }
}

pub(super) fn bind(
    image_name: &str,
    image: &LoadedImage,
    resolver: &dyn ImportResolver,
    policy: UnimplementedPolicy,
    main_image: bool,
) -> Result<BindReport> {
    let observer = Observer {
        inner: resolver,
        dispatch: RefCell::default(),
    };
    let bind_result = image.bind_imports(&observer, policy);
    let resolutions = observer.dispatch.into_inner();
    if resolutions.is_empty() && !main_image {
        return bind_result;
    }
    let binding_complete = bind_result.is_ok();
    let wrapper = ffx::dispatch_address();
    let original = ffx::original_dispatch_address();
    let mut seen = 0;
    let mut resolved = 0;
    let mut wrapper_slots = 0;
    let mut resolution_iter = resolutions.into_iter();
    let dirs = [
        ("regular", &image.info().imports),
        ("delay_eager", &image.info().delay_imports),
    ];
    for (table, modules) in dirs {
        for module in modules {
            for entry in &module.entries {
                if !is_dispatch(&module.dll, &entry.symbol) {
                    continue;
                }
                seen += 1;
                let resolution = resolution_iter.next();
                let resolved_target = match resolution {
                    Some(Resolution::Found { address, .. }) => Some(address),
                    _ => None,
                };
                resolved += usize::from(resolved_target.is_some());
                let iat_rva = entry.iat_slot_rva;
                let iat_target = image.read_import_target(iat_rva);
                let resolution_is_wrapper = wrapper.is_some() && wrapper == resolved_target;
                let iat_is_wrapper = wrapper.is_some() && wrapper == iat_target;
                wrapper_slots += usize::from(iat_is_wrapper);
                let reason = if !binding_complete {
                    "image_bind_failed"
                } else if resolved_target.is_none() {
                    "unresolved_stub"
                } else if iat_target.is_none() {
                    "iat_unreadable"
                } else if resolved_target != iat_target {
                    "iat_target_differs"
                } else if iat_is_wrapper {
                    "wrapper_bound"
                } else if original.is_some() && original == iat_target {
                    "original_bound"
                } else {
                    "other_target_bound"
                };
                if seen <= 32 {
                    tracing::info!(
                        pid = std::process::id(), image = image_name, dll = %module.dll, symbol = %entry.symbol,
                        table, iat_rva, original_registered = original.is_some(),
                        ?resolution, ?resolved_target, resolution_is_wrapper, ?iat_target, iat_is_wrapper,
                        binding_complete, reason, "FidelityFX import binding"
                    );
                }
            }
        }
    }
    let reason = if seen == 0 {
        "no_named_import"
    } else if binding_complete {
        "image_bound"
    } else {
        "image_bind_failed"
    };
    tracing::info!(
        pid = std::process::id(),
        image = image_name,
        dll = ffx::LOADER,
        symbol = ffx::SYMBOL,
        seen,
        resolved,
        unresolved = seen - resolved,
        wrapper_slots,
        binding_complete,
        reason,
        "FidelityFX import totals"
    );
    bind_result
}

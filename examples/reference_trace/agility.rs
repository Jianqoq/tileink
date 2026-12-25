// Only export these symbols when packaging the matching Agility runtime.
// Ordinary builds leave them unexported and use the system D3D12 runtime.
#[unsafe(no_mangle)]
pub static D3D12SDKVersion: u32 = 620;
#[unsafe(no_mangle)]
pub static D3D12SDKPath: &[u8; b".\\Tileink.D3D12.620\\\0".len()] = b".\\Tileink.D3D12.620\\\0";

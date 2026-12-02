# brarchive-gui

Interfaz gráfica para archivos Bedrock Archive (`.brarchive`). Usa la misma librería (`brarchive`) que el CLI.

Pestañas: **Decodificar**, **Codificar**, **Listar** e **Instrucciones** (explicación de uso dentro de la propia aplicación).
Admite arrastrar y soltar archivos/carpetas y muestra un registro de lo que hace.

## Obtener el ejecutable

### Opción A: sin instalar nada (GitHub Actions)
1. Sube este proyecto a GitHub.
2. Ve a **Actions → Build GUI → Run workflow**.
3. Al terminar, descarga de **Artifacts**:
   - `brarchive-gui-windows-x86_64` → `brarchive-gui.exe`
   - `brarchive-gui-linux-x86_64` → `.tar.gz` con el ejecutable `brarchive-gui` (x86_64)

Al publicar un tag `vX.Y.Z`, `release.yml` también adjunta ambos al Release.

### Opción B: compilar en tu equipo
Necesitas [Rust](https://rustup.rs).

```shell
cargo build --release -p brarchive-gui
```
El resultado queda en `target/release/brarchive-gui` (`.exe` en Windows).

En Linux instala antes (Debian/Ubuntu):
```shell
sudo apt install libxkbcommon-dev libwayland-dev libgl1-mesa-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Ejecutable de Linux: `chmod +x brarchive-gui && ./brarchive-gui`

## Notas
- Si `cargo fmt --check` falla en CI, ejecuta `cargo fmt` una vez.
- Al extraer se rechazan nombres de entrada con rutas inseguras (`..`, rutas absolutas).

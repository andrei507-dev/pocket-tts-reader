"""Собирает архив для скачивания: release.py ПАПКА_С_БИБЛИОТЕКАМИ_VC++

Программу перед этим собрать в target/clean с --remap-path-prefix, чтобы внутри не осталось имён папок.
Голоса, книги, настройки и cache в архив не попадают: список файлов задан здесь явно.
"""
import hashlib, re, subprocess, sys, zipfile
from pathlib import Path

root = Path(__file__).parent
version = re.search(r'^version = "(.+)"', (root / "Cargo.toml").read_text("utf-8"), re.M)[1]
model = "custom_models/Shtorm_PocketTTS_RU_v2_fast"
onnx = ["flow_lm_flow", "flow_lm_flow_int8", "flow_lm_main", "flow_lm_main_int8", "mimi_decoder", "mimi_encoder", "text_conditioner"]

files = {"Pocket-TTS-Reader.exe": root / "target/clean/release/Pocket-TTS-Reader.exe",
         "LICENSE.txt": root / "LICENSE",
         "Как пользоваться.txt": root / "assets/Как пользоваться.txt",
         "Запуск без видеокарты.cmd": root / "assets/Запуск без видеокарты.cmd"}
for name in ["msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"]:
    files[name] = Path(sys.argv[1]) / name
# Данные и словари — ровно те, что в истории изменений.
tracked = subprocess.run(["git", "ls-files", "-z", "data", "licenses", "custom_*.txt"], cwd=root, capture_output=True, check=True).stdout.decode().split("\0")
for name in [n for n in tracked if n] + ["data/stress/silero_stress.safetensors", "runtime/onnxruntime.dll", "runtime/ONNX-Runtime-LICENSE.txt",
                                         f"{model}/tokenizer.model"] + [f"{model}/onnx/{n}.onnx" for n in onnx]:
    files[name] = root / name

data = files["Pocket-TTS-Reader.exe"].read_bytes()
assert b"C:\\Users" not in data and b"C:/Users" not in data, "в программе остались имена папок"
out = root / "выпуск" / f"Pocket-TTS-Reader-{version}-windows.zip"
out.parent.mkdir(exist_ok=True)
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
    for name, path in files.items():
        z.write(path, "Pocket-TTS Reader/" + name)
digest = hashlib.sha256(out.read_bytes()).hexdigest()
print(f"{out.name}: файлов {len(files)}, {out.stat().st_size / 1e6:.0f} МБ, sha256 {digest}")

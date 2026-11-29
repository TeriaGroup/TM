"""Build target/release/TM-Setup.exe for Windows x64. Requires Rust/MSVC, Python 3.11+,
.NET SDK (build only) and Windows .NET Framework. End users need only the offline EXE.
Run: python packaging/build.py   |   --offline reuses a verified build cache.
Private releases: set TM_RELEASES_READ_TOKEN for the build or provision the per-user
DPAPI file %LOCALAPPDATA%\\TeriaGroup\\TM\\Build\\releases-read.dpapi. The token is
distributed in task-manager.exe; only use the intended read-only repository credential.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import tomllib
import urllib.request
import uuid
import zipfile
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
TARGET = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
CACHE = Path(os.environ.get("TM_BUILD_CACHE", TARGET / "setup-cache")).resolve()
WIX = "5.0.2"
ASSETS = {
    "LibreHardwareMonitor-v0.9.6.zip": ("https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases/download/v0.9.6/LibreHardwareMonitor.zip", "086d9f1b5a99e643edc2cfaaac16051685b551e4c5ac0b32a57c58c0e529c001"),
    "PawnIO_setup.exe": ("https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe", "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032"),
    "modules.zip": ("https://codeload.github.com/namazso/PawnIO.Modules/zip/e12a858d952461ee2e919897cacbff7f905fe370","bf64a7dd05f5d634fe2b38ade90e82d7e4fc4bb97958cdc2275806f215d31cf7"),
    "gpu-modules-signed.zip": ("https://github.com/namazso/PawnIO.Modules/releases/download/0.2.11/release_0_2_11.zip","43608cb89bc84247fef1368a139013f7d043e17db6d6c8dfc9b46bf0905a81f4"),
    "gpu-modules-src.zip": ("https://codeload.github.com/namazso/PawnIO.Modules/zip/52a7e536dff3e53c96917a28caac5e0fa6510696","3766588abec0a353aa8824a1f138a443a4e54c62a38eec30b2d44d770c59e62a"),
    "lhm-src.zip": ("https://codeload.github.com/LibreHardwareMonitor/LibreHardwareMonitor/zip/3d331e3370efb858411f19511373eff65a218701","5a83ee3f504a85efb6afee4112447e60caca1b7ec2e2d71f4651570b8b9b4230"),
    "ram-src.zip": ("https://codeload.github.com/Blacktempel/RAMSPDToolkit/zip/3b47b960e0830fef344624ad5e389675d5f0a1ce","a1a0b3c3e94fea2d88a70abb74a08776a7602866b1e2d6ea6c3ab262dda925ba"),
    "black-src.zip": ("https://codeload.github.com/Blacktempel/BlackSharp/zip/c70b735c6cec123ee8a046ac4a0bc6c606f52cf0","ab50d38c8cfec1cc041d924730bc417b6d9c81b5b0ff542572a03ad9163cdc1e"),
    "disk-src.zip": ("https://codeload.github.com/Blacktempel/DiskInfoToolkit/zip/25319eae5781e75bcf141e844ceab2afe94d40ea","2df4f067370fc3bb338ce60bdee12879c67ee5377d72e6cc8d79167001039102"),
    "hid.nupkg": ("https://api.nuget.org/v3-flatcontainer/hidsharp/2.6.4/hidsharp.2.6.4.nupkg","cf55d4b4d7b42dc1d8496b7b592ba00d1ecd48a70bc07bd8dabd3e9976d108e7"),
}
LIBS = ["LibreHardwareMonitorLib","RAMSPDToolkit-NDD","HidSharp","DiskInfoToolkit","BlackSharp.Core",
        "System.Memory","System.Runtime.CompilerServices.Unsafe","System.Numerics.Vectors","System.Buffers"]
def run(*args, cwd=ROOT, env=None):
    subprocess.run([str(s) for s in args], check=True, cwd=cwd, env=env)

def cargo_environment():
    env = os.environ.copy()
    name = "TM_RELEASES_READ_TOKEN"
    path = Path(env["LOCALAPPDATA"]) / "TeriaGroup/TM/Build/releases-read.dpapi"
    token = env.get(name)
    if token is None and path.is_file():
        powershell = Path(env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        script = (
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; "
            "$bytes=[IO.File]::ReadAllBytes($env:TM_BUILD_DPAPI_PATH); "
            "$plain=[Security.Cryptography.ProtectedData]::Unprotect($bytes,$null,'CurrentUser'); "
            "[Console]::OpenStandardOutput().Write($plain,0,$plain.Length)"
        )
        result = subprocess.run(
            [powershell, "-NoProfile", "-NonInteractive", "-Command", script],
            env={**env, "TM_BUILD_DPAPI_PATH": str(path)}, capture_output=True,
        )
        if result.returncode:
            raise SystemExit("Cannot decrypt the TM releases credential for this Windows user.")
        token = result.stdout.decode("ascii", errors="replace")
    if token is not None:
        if not token or not all(33 <= ord(c) <= 126 for c in token):
            raise SystemExit("The TM releases credential must be a non-empty ASCII token without whitespace.")
        env[name] = token
    return env
def assets(offline):
    CACHE.mkdir(parents=True, exist_ok=True)
    for name,(url,digest) in ASSETS.items():
        f=CACHE/name
        if f.exists() and hashlib.sha256(f.read_bytes()).hexdigest()==digest: continue
        if offline: raise RuntimeError("Missing or invalid offline asset: "+name)
        with urllib.request.urlopen(urllib.request.Request(url,headers={"User-Agent":"TM-package"}),timeout=90) as r: data=r.read(48*1024*1024)
        if hashlib.sha256(data).hexdigest()!=digest: raise RuntimeError("Unexpected asset hash: "+name)
        f.write_bytes(data)
def wix(offline):
    path=CACHE/"tools"/"wix.exe"; os.environ["DOTNET_CLI_HOME"]=str(CACHE);os.environ["WIX_EXTENSIONS"]=str(CACHE/"wixext")
    os.environ.update(DOTNET_CLI_TELEMETRY_OPTOUT="1",DOTNET_NOLOGO="true")
    if not path.is_file():
        if offline: raise RuntimeError("WiX build tools are not cached")
        run("dotnet","tool","install","wix","--version",WIX,"--tool-path",path.parent)
    if not subprocess.check_output([path,"--version"],text=True).strip().split("+")[0]==WIX: raise RuntimeError("Unexpected WiX version")
    extensions=[]
    for name in ["BootstrapperApplications","Util"]:
        ext="WixToolset."+name+".wixext"
        base=Path(os.environ["WIX_EXTENSIONS"])/".wix"/"extensions"/ext/WIX/"wixext5"
        dll=base/(ext+".dll")
        if not dll.is_file():
            if offline: raise RuntimeError("Missing cached WiX extension: "+ext)
            run(path,"extension","add",ext+"/"+WIX,"-g")
        extensions.extend(["-ext",dll])
    return path,extensions
def stage_sensor(d):
    d.mkdir(parents=True,exist_ok=True)
    shutil.copy2(TARGET/"release/tm_windows.dll",d/"TM.CpuMonitor.dll")
    with zipfile.ZipFile(CACHE/"LibreHardwareMonitor-v0.9.6.zip") as z:
        for n in LIBS: (d/(n+".dll")).write_bytes(z.read(n+".dll"))
        (d/"TM.Hardware.exe.config").write_bytes(z.read("LibreHardwareMonitor.exe.config"))
    csc=Path(os.environ["WINDIR"])/"Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    module=d.parent/"Nvidia.bin"
    with zipfile.ZipFile(CACHE/"gpu-modules-signed.zip") as z: module.write_bytes(z.read("Nvidia.bin"))
    args=["/nologo","/target:exe","/platform:x64","/optimize+","/resource:"+str(module)+",TM.Nvidia.bin","/r:System.ServiceProcess.dll","/r:System.Management.dll","/r:System.Web.Extensions.dll",
        *["/r:"+str(d/(n+".dll")) for n in LIBS[:2]],*sorted((ROOT/"hardware").glob("*.cs"))]
    run(csc,"/out:"+str(d/"TM.Hardware.exe"),*args)
    contract=d/"Contract.exe"
    run(csc,"/out:"+str(contract),"/main:TM.Hardware.Contract",*args,ROOT/"hardware/tests/Contract.cs")
    run(contract);contract.unlink()
def personal_menu(stage,wx):
    src=ROOT/"packaging"/"start-menu"
    launcher=stage/"TM.StartMenu.exe"; contract=stage/"MenuContract.exe"
    csc=Path(os.environ["WINDIR"])/"Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    args=["/nologo","/codepage:65001","/platform:x64","/optimize+","/r:System.Windows.Forms.dll",src/"Launcher.cs"]
    run(csc,"/target:winexe","/win32icon:"+str(ROOT/"crates/tm-ui/app.ico"),"/out:"+str(launcher),*args)
    setup=stage/"setup";setup.mkdir()
    config=src/"Configure.cs"
    run(csc,"/nologo","/codepage:65001","/target:winexe","/platform:x64","/optimize+","/r:System.Windows.Forms.dll",
        "/win32icon:"+str(ROOT/"crates/tm-ui/app.ico"),"/out:"+str(setup/"TM.MenuChoice.exe"),config)
    run(csc,"/target:exe","/define:CONTRACT","/main:TM.Setup.Contract","/out:"+str(contract),*args,config,src/"Contract.cs");run(contract)
    msi=setup/"TM-StartMenu.msi"
    code=uuid.uuid5(uuid.UUID("aa49ce1f-2568-4b7f-8316-f4f48ed37644"),VERSION)
    run(wx,"build",src/"product.wxs","-arch","x64","-d","Version="+VERSION,"-d","MenuLauncher="+str(launcher),
        "-d","MenuProductCode="+str(code),"-d","MenuGuard="+str(TARGET/"release/tm_menu_guard.dll"),
        "-o",msi,"-intermediateFolder",stage/"menu-obj",cwd=stage)
    (setup/"TM-StartMenu.wixpdb").unlink(missing_ok=True)
def notices(d,offline):
    d.mkdir();shutil.copy(ROOT/"packaging/THIRD-PARTY.txt",d)
    with zipfile.ZipFile(CACHE/"hid.nupkg") as z:(d/"HIDSharp-LICENSE.txt").write_bytes(z.read("LICENSE.txt"))
    with zipfile.ZipFile(d/"hardware-sources.zip","w",zipfile.ZIP_DEFLATED) as out:
        for name in ["modules.zip","gpu-modules-src.zip","lhm-src.zip","ram-src.zip","disk-src.zip","black-src.zip"]:
            with zipfile.ZipFile(CACHE/name) as src:
                for entry in src.infolist():
                    p=Path(entry.filename)
                    if entry.is_dir(): continue
                    # Ship source and build inputs, not unused GUIs or alternative kernel-driver binaries.
                    if p.suffix.lower() in {".cs",".csproj",".props",".targets",".p",".inc",".h",".c",".cpp",".cmake",".txt",".md",".sln",".py",".yml",".ps1",".rc",".json"} or p.name.startswith(("LICENSE","COPYING","NOTICE")):
                        out.writestr(entry.filename,src.read(entry))
        for p in sorted((ROOT/"hardware").glob("*.cs")):out.write(p,"TM-Hardware/"+p.name)
    meta=json.loads(subprocess.check_output(["cargo","metadata","--locked","--format-version=1","--filter-platform","x86_64-pc-windows-msvc",*(["--offline"] if offline else [])],cwd=ROOT))
    with zipfile.ZipFile(d/"rust-licenses.zip","w",zipfile.ZIP_DEFLATED,strict_timestamps=False) as z:
        for crate in meta["packages"]:
            if not crate.get("source"):continue
            base=Path(crate["manifest_path"]).parent; dest=crate["name"]+"-"+crate["version"]+"/"
            z.writestr(dest+"metadata.txt",(crate.get("license") or "")+"\n"+(crate.get("repository") or ""))
            for p in base.iterdir():
                if p.is_file() and p.name.upper().startswith(("LICENSE","LICENCE","COPYING","NOTICE","OFL")):z.write(p,dest+p.name)
def payload(stage,path):
    ns="http://wixtoolset.org/schemas/v4/wxs"
    root=ET.Element("Wix",xmlns=ns);group=ET.SubElement(ET.SubElement(root,"Fragment"),"ComponentGroup",Id="Payload")
    for sub,directory in [("sensors","SensorsDir"),("licenses","NoticesDir"),("setup","SetupDir")]:
        for f in sorted((stage/sub).iterdir()):
            if f.name=="TM.Hardware.exe":continue
            ident="F"+hashlib.sha256((sub+"/"+f.name).encode()).hexdigest()[:20]
            c=ET.SubElement(group,"Component",Id="C"+ident,Directory=directory,Guid=str(uuid.uuid5(uuid.UUID("40aaf5a0-076e-448d-b240-b09aa7332545"),sub+"/"+f.name)))
            ET.SubElement(c,"File",Id=ident,Source=str(f),KeyPath="yes")
    ET.ElementTree(root).write(path,encoding="utf-8",xml_declaration=True)
def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--offline",action="store_true");args=ap.parse_args()
    if os.name!="nt" or platform.machine().lower() not in {"amd64","x86_64"}:raise SystemExit("Build on Windows x64.")
    assets(args.offline);wx,ext=wix(args.offline)
    run("cargo","build","--release","--locked","-p","tm-ui","-p","tm-windows","-p","tm-menu-guard","--target-dir",TARGET,*(["--offline"] if args.offline else []),env=cargo_environment())
    release=TARGET/"release"; out=release/"TM-Setup.exe"
    with tempfile.TemporaryDirectory(dir=TARGET,prefix="package-") as temp:
        stage=Path(temp); d=stage/"sensors"; stage_sensor(d);notices(stage/"licenses",args.offline)
        personal_menu(stage,wx)
        shutil.copy2(release/"task-manager.exe",stage/"task-manager.exe"); payload(stage,stage/"payload.wxs")
        msi=stage/"TM-x64.msi"; setup=stage/"TM-Setup.exe"; manifest=ROOT/"packaging"
        # Keep the notice editable as UTF-8; Windows RichEdit reads the RTF's declared code page.
        notice=stage/"notice.rtf"
        notice.write_bytes((manifest/"notice.ru.rtf.in").read_text(encoding="utf-8").encode("cp1251"))
        run(wx,"build",manifest/"product.wxs",stage/"payload.wxs","-arch","x64","-d","Version="+VERSION,"-d","Stage="+str(stage),
            "-d","MenuGuard="+str(release/"tm_menu_guard.dll"),"-o",msi,"-intermediateFolder",stage/"msi-obj",cwd=stage)
        run(wx,"build",manifest/"bundle.wxs",*ext,"-arch","x64","-d","Version="+VERSION,"-d","Msi="+str(msi),"-d","Driver="+str(CACHE/"PawnIO_setup.exe"),
            "-d","SetupTheme="+str(manifest/"setup-theme.xml"),
            "-d","Notice="+str(notice),"-d","SetupStrings="+str(manifest/"setup.ru.wxl"),"-o",setup,"-intermediateFolder",stage/"bundle-obj",cwd=stage)
        # The release directory doubles as the unpacked user-mode build on the developer machine.
        for sub in ["sensors","licenses","setup"]:shutil.copytree(stage/sub,release/sub,dirs_exist_ok=True)
        shutil.copy2(setup,out)
    print(str(out),out.stat().st_size,hashlib.sha256(out.read_bytes()).hexdigest())
if __name__=="__main__":main()

import { existsSync, mkdirSync, copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

// Persist the release fix outside gen/: safe to rerun after every android init.
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const main = join(root, "src-tauri/gen/android/app/src/main");
const manifest = join(main, "AndroidManifest.xml");

function syncBackupRules() {
  // Tauri uses Android's application data directory (the backup "root" domain).
  // Include individual host-owned files so new plugin and login profiles stay private.
  const settings = ["security.json", "hpp/.domain-rules.json", "hpp/resolver-preferences.json"];
  const personal = ["hpp/library.json", "hpp/.library-progress", "app_webview/Default/Local Storage", "app_webview/Local Storage"];
  function includes(paths, indent, flags = "") {
    return paths.map(path => `${indent}<include domain="root" path="${path}"${flags}/>`).join("\n");
  }
  function resource(name, body) {
    const path = join(main, "res", name);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, `<?xml version="1.0" encoding="utf-8"?>\n${body}\n`);
  }

  const general = includes(settings, "  ");
  const encrypted = includes(personal, "  ", ' requireFlags="clientSideEncryption"');
  resource("xml/backup_rules.xml", `<full-backup-content>\n${general}\n</full-backup-content>`);
  resource("xml-v28/backup_rules.xml", `<full-backup-content>\n${general}\n${encrypted}\n</full-backup-content>`);
  const all = includes([...settings, ...personal], "    ");
  resource("xml/data_extraction_rules.xml", `<data-extraction-rules>
  <cloud-backup disableIfNoEncryptionCapabilities="true">
${all}
  </cloud-backup>
  <device-transfer>
${all}
  </device-transfer>
</data-extraction-rules>`);
}

if (existsSync(manifest)) {
  const java = join(main, "java/com/hghub/player");
  mkdirSync(java, { recursive: true });
  copyFileSync(join(root, "src-tauri/android/OrientationPlugin.kt"), join(java, "OrientationPlugin.kt"));
  copyFileSync(join(root, "src-tauri/android/LoginWebViewProfile.kt"), join(java, "LoginWebViewProfile.kt"));
  for (const name of ["LoginWebViewPlugin.kt", "LoginWebViewActivity.kt", "PluginDocumentsPlugin.kt", "PluginDocumentPaths.kt"]) {
    copyFileSync(join(root, "src-tauri/android", name), join(java, name));
  }
  const test = join(main, "../androidTest");
  const testJava = join(test, "java/com/hghub/player");
  mkdirSync(testJava, { recursive: true });
  copyFileSync(join(root, "src-tauri/android/tests/LoginProfileIsolationTest.kt"), join(testJava, "LoginProfileIsolationTest.kt"));
  copyFileSync(join(root, "src-tauri/android/tests/AndroidManifest.xml"), join(test, "AndroidManifest.xml"));
  copyFileSync(join(root, "src-tauri/android/tests/ProcessLoginIsolationTest.kt"), join(testJava, "ProcessLoginIsolationTest.kt"));
  const unit = join(main, "../test/java/com/hghub/player");
  mkdirSync(unit, { recursive: true });
  copyFileSync(join(root, "src-tauri/android/tests/PluginDocumentPathsTest.kt"), join(unit, "PluginDocumentPathsTest.kt"));
  const debug = join(main, "../debug");
  const debugJava = join(debug, "java/com/hghub/player");
  mkdirSync(debugJava, { recursive: true });
  copyFileSync(join(root, "src-tauri/android/tests/process/ProcessIsolationFixture.kt"), join(debugJava, "ProcessIsolationFixture.kt"));
  copyFileSync(join(root, "src-tauri/android/tests/process/AndroidManifest.xml"), join(debug, "AndroidManifest.xml"));
  mkdirSync(join(main, "res/xml"), { recursive: true });
  copyFileSync(join(root, "src-tauri/android/network_security_config.xml"), join(main, "res/xml/network_security_config.xml"));
  syncBackupRules();
  let xml = readFileSync(manifest, "utf8");
  xml = xml.replace(/<application\b[^>]*>/, application => {
    for (const [name, resource] of Object.entries({
      networkSecurityConfig: "network_security_config",
      fullBackupContent: "backup_rules",
      dataExtractionRules: "data_extraction_rules",
    })) {
      const attribute = `android:${name}="@xml/${resource}"`;
      const existing = new RegExp(`android:${name}="[^"]*"`);
      application = existing.test(application)
        ? application.replace(existing, attribute)
        : application.replace("<application", `<application\n        ${attribute}`);
    }
    return application;
  });
  if (!xml.includes('android:name=".LoginWebViewActivity"')) {
    xml = xml.replace("</application>", '    <activity android:name=".LoginWebViewActivity" android:exported="false" android:process=":hpp_login" android:configChanges="orientation|keyboardHidden|keyboard|screenSize|screenLayout|smallestScreenSize|uiMode" android:theme="@android:style/Theme.Material.Light.NoActionBar" />\n    </application>');
  }
  writeFileSync(manifest, xml);
  console.log("[android] 已同步網絡及備份設定");
}

using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using UnityEditor;
#if UNITY_6000_0_OR_NEWER
using UnityEditor.Build.Profile;
#endif
using UnityEditor.Build.Reporting;
using UnityEditor.iOS.Xcode;
using UnityEngine;

namespace TBuildTool.Editor
{
    /// <summary>
    /// 命令行打包入口（供 TBuildTool 网页打包工具通过 Unity.exe -batchmode -executeMethod 调用）。
    /// 本脚本属于 TBuildTool 工程内辅助插件（TBuildTool/unity），安装于 Assets/TBuildTool/Editor/。
    ///
    /// 用法：
    ///   Unity.exe -batchmode -nographics -quit \
    ///     -projectPath <项目路径> \
    ///     -executeMethod TBuildTool.Editor.BuildCommand.Build \
    ///     [-profilePath Assets/Settings/Build Profiles/Xxx.asset] \ （可选；Unity 6+ 用 Build Profile，旧版未传时按工程默认配置构建）
    ///     -outputDirectory <输出目录> \
    ///     [-wallpaperTarget 13] \                     （可选，13=Android, 19=Win64, 5=Win86, 9=iOS）
    ///     [-dev true] \                               （可选，开启 Development Build）
    ///     [-buildAddressables true/方法名] \          （可选，构建前先打包 Addressables）
    ///     [-androidBuildKind apk|aab|gradleProject] \ （可选，安卓构建目标：APK / AAB / 导出 Android Studio 工程，默认 apk）
    ///     [-keystoreName KeyStore/user.keystore] \   （可选，安卓签名文件覆盖）
    ///     [-keystoreAlias key] \                      （可选，别名覆盖）
    ///     [-keystorePass <keystore密码>] \            （可选，安卓必填否则签名失败）
    ///     [-keyaliasPass <key密码>] \                （可选，默认同 keystorePass）
    ///     [-versionCode <数字>] \                     （可选，安卓 bundleVersionCode）
    ///     -logFile <日志路径>
    /// </summary>
    public static class BuildCommand
    {
        public static void Build()
        {
            using var progressReporter = new BuildProgressReporter();
            string[] args = Environment.GetCommandLineArgs();
            string profilePath   = GetArg(args, "-profilePath");
            string outputDirectory = GetArg(args, "-outputDirectory");
            // Keep explicit file paths supported for existing CLI integrations.
            string outputPath = outputDirectory ?? GetArg(args, "-outputPath");
            string keystoreName  = GetArg(args, "-keystoreName");
            string keystoreAlias = GetArg(args, "-keystoreAlias");
            string keystorePass  = GetArg(args, "-keystorePass");
            string keyaliasPass  = GetArg(args, "-keyaliasPass");
            string devArg        = GetArg(args, "-dev") ?? GetArg(args, "-development");
            string addrArg       = GetArg(args, "-buildAddressables") ?? GetArg(args, "-addressables");
            string androidKind   = GetArg(args, "-androidBuildKind");
            string iosSigningStyle = GetArg(args, "-iosSigningStyle");
            string iosTeamId = GetArg(args, "-iosTeamId");
            string iosSigningIdentity = GetArg(args, "-iosSigningIdentity");
            string iosProvisioningProfile = GetArg(args, "-iosProvisioningProfile");

            if (string.IsNullOrEmpty(outputPath))
            {
                Debug.LogError("[TBuildTool] 缺少 -outputDirectory（或兼容参数 -outputPath），无法构建。");
                EditorApplication.Exit(1);
                return;
            }

            // 有 Build Profile（Unity 6+）时走 Profile 构建；否则（旧版 Unity 无 Profile）走经典 BuildPipeline，
            // 默认读取工程自身配置（EditorBuildSettings 场景 + 当前激活目标）。
            bool useProfile = false;
#if UNITY_6000_0_OR_NEWER
            useProfile = !string.IsNullOrEmpty(profilePath);
#endif
            if (!string.IsNullOrEmpty(profilePath) && !useProfile)
            {
                Debug.LogError("[TBuildTool] 当前 Unity 版本不支持 Build Profile，请清空 -profilePath 后按工程默认配置构建。");
                EditorApplication.Exit(1);
                return;
            }
#if UNITY_6000_0_OR_NEWER
            BuildProfile profile = null;
            if (useProfile)
            {
                BuildProgressReporter.Report("加载 Build Profile");
                profile = AssetDatabase.LoadAssetAtPath<BuildProfile>(profilePath);
                if (profile == null)
                {
                    Debug.LogError("[TBuildTool] 找不到 Build Profile: " + profilePath);
                    EditorApplication.Exit(1);
                    return;
                }
                // 先激活 Profile，避免批处理/CI 下出现 "Build profile is invalid" 问题
                try { BuildProfile.SetActiveBuildProfile(profile); }
                catch (Exception e)
                {
                    Debug.LogError("[TBuildTool] 激活 Profile 失败: " + e.Message);
                    EditorApplication.Exit(1);
                    return;
                }
            }
#endif

            ApplicationPaths.Capture();

            // 目标平台：优先用显式传入的 -wallpaperTarget（数字或名称），否则取当前激活目标。
            BuildTarget target = EditorUserBuildSettings.activeBuildTarget;
            string btArg = GetArg(args, "-wallpaperTarget");
            if (!string.IsNullOrEmpty(btArg))
            {
                if (int.TryParse(btArg, out int btInt))
                    target = (BuildTarget)btInt;
                else if (Enum.TryParse(btArg, true, out BuildTarget btEnum))
                    target = btEnum;
            }

            // 安卓签名注入（仅 Android 目标）
            ApplyAndroidSigning(target, keystoreName, keystoreAlias, keystorePass, keyaliasPass);

            // 安卓构建目标类型（仅 Android 目标）：apk（默认）/ aab / gradleProject（导出 Android Studio 工程）
            ApplyAndroidBuildKind(target, androidKind);

            // 安卓构建号（bundleVersionCode）：网页工具自动递增后通过 -versionCode 传入
            string versionCodeArg = GetArg(args, "-versionCode");
            if (target == BuildTarget.Android && !string.IsNullOrEmpty(versionCodeArg)
                && int.TryParse(versionCodeArg, out int versionCode) && versionCode > 0)
            {
                PlayerSettings.Android.bundleVersionCode = versionCode;
                Debug.Log($"[TBuildTool] 安卓构建号(bundleVersionCode) → {versionCode}");
            }

            // ── 需求 3：构建 Addressables 资源包 ──
            bool needBuildAddressables = !string.IsNullOrEmpty(addrArg) && !string.Equals(addrArg, "false", StringComparison.OrdinalIgnoreCase);
            if (needBuildAddressables)
            {
                string customMethod = (string.Equals(addrArg, "true", StringComparison.OrdinalIgnoreCase) || string.Equals(addrArg, "1", StringComparison.OrdinalIgnoreCase)) ? null : addrArg;
                BuildProgressReporter.Report("构建 Addressables 资源");
                bool addrOk = ExecuteAddressablesBuild(customMethod);
                if (!addrOk)
                {
                    Debug.LogError("[TBuildTool] Addressables 构建失败，中止后续构建。");
                    EditorApplication.Exit(1);
                    return;
                }
            }

            // ── 需求 5：DEV (Development Build) 选项 ──
            BuildOptions buildOptions = BuildOptions.None;
            bool isDev = !string.IsNullOrEmpty(devArg) &&
                         (string.Equals(devArg, "true", StringComparison.OrdinalIgnoreCase) ||
                          string.Equals(devArg, "1", StringComparison.OrdinalIgnoreCase) ||
                          string.Equals(devArg, "dev", StringComparison.OrdinalIgnoreCase));
            if (isDev)
            {
                buildOptions |= BuildOptions.Development | BuildOptions.AllowDebugging;
                Debug.Log("[TBuildTool] 🐞 已开启 DEV (Development Build) 调试模式");
            }

            string outputFilePath;
            try
            {
                outputFilePath = outputDirectory == null
                    ? outputPath
                    : ResolveOutputPath(outputDirectory, target);
                string dir = Path.GetDirectoryName(outputFilePath);
                if (!string.IsNullOrEmpty(dir))
                    Directory.CreateDirectory(dir);
            }
            catch (Exception e)
            {
                Debug.LogError("[TBuildTool] 无法确定构建输出路径: " + e.Message);
                EditorApplication.Exit(1);
                return;
            }

            // ── 构建进度钩子：扫描 Editor 下所有接入 IBuildProgress 的类，执行构建前阶段 ──
            var context = new BuildProgressContext
            {
                profilePath = profilePath,
                target      = target,
                outputPath  = outputFilePath,
            };
            var hooks = ScanBuildProgressHooks();
            Debug.Log("[TBuildTool] BuildProgress 钩子：" + hooks.Count + " 个"
                + (hooks.Count > 0 ? " → " + string.Join("、", hooks.ConvertAll(h => h.GetType().Name)) : ""));
            BuildProgressReporter.Report("执行构建前项目步骤");
            InvokeBuildProgress(hooks, context, h => h.OnBeginBuild(context), "OnBeginBuild");

#if UNITY_6000_0_OR_NEWER
            string buildLabel = useProfile ? ("profile=\"" + (profile != null ? profile.name : "") + "\"") : "工程默认配置（经典 BuildPipeline）";
#else
            string buildLabel = "工程默认配置（经典 BuildPipeline）";
#endif
            Debug.Log($"[TBuildTool] 开始构建 {buildLabel} target={target} (Options={buildOptions})");
            Debug.Log($"[TBuildTool] 输出目标路径: {outputFilePath}");

            BuildReport report = null;
            try
            {
                BuildProgressReporter.Report("构建 Player");
#if UNITY_6000_0_OR_NEWER
                if (useProfile)
                {
                    report = BuildPipeline.BuildPlayer(new BuildPlayerWithProfileOptions
                    {
                        buildProfile = profile,
                        locationPathName = outputFilePath,
                        options = buildOptions,
                    });
                }
                else
#endif
                {
                    // 旧版 Unity（无 Build Profile）：使用工程自身的 Build Settings 场景列表与目标平台。
                    var scenes = new List<string>();
                    foreach (var s in EditorBuildSettings.scenes)
                    {
                        if (s != null && s.enabled && !string.IsNullOrEmpty(s.path))
                            scenes.Add(s.path);
                    }
                    if (scenes.Count == 0)
                    {
                        Debug.LogError("[TBuildTool] 工程 EditorBuildSettings 中没有启用的场景，无法构建。");
                        EditorApplication.Exit(1);
                        return;
                    }
                    report = BuildPipeline.BuildPlayer(new BuildPlayerOptions
                    {
                        scenes = scenes.ToArray(),
                        locationPathName = outputFilePath,
                        target = target,
                        options = buildOptions,
                    });
                }
            }
            catch (Exception e)
            {
                Debug.LogError("[TBuildTool] 构建抛出异常: " + e);
                context.cancelled = true;
                InvokeBuildProgress(hooks, context, h => h.OnCancelled(context), "OnCancelled");
                EditorApplication.Exit(1);
                return;
            }

            context.report = report;

            // ── 构建结果分发到对应时期：取消 → OnCancelled；其余（成功/失败）→ OnFinishedBuild ──
            if (report.summary.result == BuildResult.Cancelled)
            {
                context.cancelled = true;
                InvokeBuildProgress(hooks, context, h => h.OnCancelled(context), "OnCancelled");
            }
            else
            {
                context.succeeded = report.summary.result == BuildResult.Succeeded;
                InvokeBuildProgress(hooks, context, h => h.OnFinishedBuild(context), "OnFinishedBuild");
            }

            if (context.succeeded)
            {
                if (target == BuildTarget.iOS)
                {
                    try
                    {
                        ApplyIosSigning(outputFilePath, iosSigningStyle, iosTeamId,
                            iosSigningIdentity, iosProvisioningProfile);
                    }
                    catch (Exception e)
                    {
                        Debug.LogError("[TBuildTool] 配置 Xcode 签名失败: " + e);
                        EditorApplication.Exit(1);
                        return;
                    }
                }
                if (outputDirectory != null)
                {
                    var result = new OutputResult
                    {
                        outputPath = Path.GetFullPath(report.summary.outputPath),
                        productName = PlayerSettings.productName,
                        version = PlayerSettings.bundleVersion,
                        target = (int)target,
                        targetName = TargetDisplayName(target),
                        versionCode = target == BuildTarget.Android ? PlayerSettings.Android.bundleVersionCode : 0,
                    };
                    File.WriteAllText(Path.Combine(outputDirectory, "build-result.json"), JsonUtility.ToJson(result));
                }
                Debug.Log($"[TBuildTool] 构建成功: {report.summary.outputPath} ({report.summary.totalSize} bytes)");
                EditorApplication.Exit(0);
            }
            else
            {
                Debug.LogError($"[TBuildTool] 构建失败: {report.summary.result}，错误数 {report.summary.totalErrors}");
                EditorApplication.Exit(1);
            }
        }

        [Serializable]
        private sealed class OutputResult
        {
            public string outputPath;
            public string productName;
            public string version;
            public int target;
            public string targetName;
            public int versionCode;
        }

        // Called after activating the Profile and applying platform settings.
        private static string TargetDisplayName(BuildTarget target)
        {
            switch (target)
            {
                case BuildTarget.StandaloneWindows: return "Windows (x86)";
                case BuildTarget.StandaloneWindows64: return "Windows (x64)";
                case BuildTarget.Android: return "Android";
                case BuildTarget.iOS: return "iOS";
                case BuildTarget.StandaloneOSX: return "macOS";
                default: return target.ToString();
            }
        }

        private static string ResolveOutputPath(string directory, BuildTarget target)
        {
            string name = PlayerSettings.productName;
            if (string.IsNullOrWhiteSpace(name))
                throw new InvalidOperationException("Player Settings 的 Product Name 不能为空。");
            foreach (char c in Path.GetInvalidFileNameChars())
                name = name.Replace(c, '_');
            switch (target)
            {
                case BuildTarget.StandaloneWindows:
                case BuildTarget.StandaloneWindows64:
                    return Path.Combine(directory, name + ".exe");
                case BuildTarget.StandaloneOSX:
                    return Path.Combine(directory, name + ".app");
                case BuildTarget.StandaloneLinux64:
                    return Path.Combine(directory, name);
                case BuildTarget.Android:
                    return Path.Combine(directory, EditorUserBuildSettings.exportAsGoogleAndroidProject
                        ? name + "-ASProject"
                        : name + (EditorUserBuildSettings.buildAppBundle ? ".aab" : ".apk"));
                case BuildTarget.iOS:
                    return Path.Combine(directory, "iOS");
                case BuildTarget.WebGL:
                    return Path.Combine(directory, name);
                default:
                    throw new NotSupportedException("尚未定义此平台的输出路径: " + target);
            }
        }

        private static void ApplyIosSigning(string projectPath, string signingStyle, string teamId,
            string signingIdentity, string provisioningProfile)
        {
            string pbxPath = PBXProject.GetPBXProjectPath(projectPath);
            var project = new PBXProject();
            project.ReadFromFile(pbxPath);
            string mainTarget = project.GetUnityMainTargetGuid();
            string frameworkTarget = project.GetUnityFrameworkTargetGuid();
            bool manual = string.Equals(signingStyle, "manual", StringComparison.OrdinalIgnoreCase);
            foreach (string targetGuid in new[] { mainTarget, frameworkTarget })
            {
                if (string.IsNullOrEmpty(targetGuid)) continue;
                project.SetBuildProperty(targetGuid, "CODE_SIGN_STYLE", manual ? "Manual" : "Automatic");
                if (!string.IsNullOrWhiteSpace(teamId))
                    project.SetBuildProperty(targetGuid, "DEVELOPMENT_TEAM", teamId.Trim());
                if (manual)
                {
                    if (!string.IsNullOrWhiteSpace(signingIdentity))
                        project.SetBuildProperty(targetGuid, "CODE_SIGN_IDENTITY", signingIdentity.Trim());
                    if (targetGuid == mainTarget && !string.IsNullOrWhiteSpace(provisioningProfile))
                        project.SetBuildProperty(targetGuid, "PROVISIONING_PROFILE_SPECIFIER", provisioningProfile.Trim());
                }
            }
            project.WriteToFile(pbxPath);
            Debug.Log("[TBuildTool] 已配置 Xcode 签名方式: " + (manual ? "Manual" : "Automatic"));
        }

        // ─────────────────────────── Addressables 构建 ───────────────────────────

        /// <summary>
        /// 执行 Addressables 构建：优先尝试用户指定的静态方法，否则反射调用官方 AddressableAssetSettings.BuildPlayerContent
        /// </summary>
        private static bool ExecuteAddressablesBuild(string customMethodName)
        {
            Debug.Log("[TBuildTool] ▶ 开始执行 Addressables 资源包构建…");
            
            // 1. 若指定了自定义构建函数（如 "MyNamespace.MyTool.BuildAddressables"）
            if (!string.IsNullOrEmpty(customMethodName))
            {
                Debug.Log($"[TBuildTool] 正在调用自定义 Addressables 构建函数: {customMethodName}");
                try
                {
                    int lastDot = customMethodName.LastIndexOf('.');
                    if (lastDot > 0)
                    {
                        string typeName = customMethodName.Substring(0, lastDot);
                        string methodName = customMethodName.Substring(lastDot + 1);
                        foreach (var asm in AppDomain.CurrentDomain.GetAssemblies())
                        {
                            var type = asm.GetType(typeName);
                            if (type != null)
                            {
                                var method = type.GetMethod(methodName, BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic);
                                if (method != null)
                                {
                                    object res = method.Invoke(null, null);
                                    if (res is bool b && !b) return false;
                                    Debug.Log("[TBuildTool] ✓ 自定义 Addressables 构建函数执行成功");
                                    return true;
                                }
                            }
                        }
                    }
                    Debug.LogWarning($"[TBuildTool] 未找到指定的静态函数 {customMethodName}，尝试使用默认 Addressables 构建…");
                }
                catch (Exception ex)
                {
                    Debug.LogError($"[TBuildTool] 调用自定义 Addressables 函数异常: {ex}");
                    return false;
                }
            }

            // 2. 默认反射调用 Unity 官方 Addressables API
            try
            {
                Type settingsType = Type.GetType("UnityEditor.AddressableAssets.Settings.AddressableAssetSettings, Unity.Addressables.Editor")
                                 ?? Type.GetType("UnityEditor.AddressableAssets.Settings.AddressableAssetSettings, Unity.Addressables");
                Type defaultObjectType = Type.GetType("UnityEditor.AddressableAssets.AddressableAssetSettingsDefaultObject, Unity.Addressables.Editor")
                                      ?? Type.GetType("UnityEditor.AddressableAssets.AddressableAssetSettingsDefaultObject, Unity.Addressables");

                if (settingsType == null || defaultObjectType == null)
                {
                    Debug.LogWarning("[TBuildTool] 项目中未找到 Addressables Editor 程序集（可能未安装 com.unity.addressables），跳过 Addressables 构建。");
                    return true;
                }

                var getSettingsMethod = defaultObjectType.GetProperty("Settings", BindingFlags.Static | BindingFlags.Public)?.GetGetMethod();
                object settingsInstance = getSettingsMethod?.Invoke(null, null);
                if (settingsInstance == null)
                {
                    Debug.LogWarning("[TBuildTool] 未找到 AddressableAssetSettings 配置资产（AddressableAssetSettingsDefaultObject.Settings 为 null），跳过。");
                    return true;
                }

                var buildPlayerContentMethod = settingsType.GetMethod("BuildPlayerContent", BindingFlags.Static | BindingFlags.Public, null, Type.EmptyTypes, null)
                                            ?? settingsType.GetMethod("BuildPlayerContent", BindingFlags.Instance | BindingFlags.Public, null, Type.EmptyTypes, null);

                if (buildPlayerContentMethod != null)
                {
                    object targetObj = buildPlayerContentMethod.IsStatic ? null : settingsInstance;
                    buildPlayerContentMethod.Invoke(targetObj, null);
                    Debug.Log("[TBuildTool] ✓ Addressables 资源包构建完成");
                    return true;
                }
                else
                {
                    Debug.LogWarning("[TBuildTool] 未能找到 AddressableAssetSettings.BuildPlayerContent 方法。");
                    return true;
                }
            }
            catch (Exception ex)
            {
                Debug.LogError("[TBuildTool] 执行 Addressables 构建时发生异常: " + ex);
                return false;
            }
        }

        // ─────────────────────────── IBuildProgress 钩子扫描 ───────────────────────────

        private static List<IBuildProgress> ScanBuildProgressHooks()
        {
            var hooks = new List<IBuildProgress>();
            var seen = new HashSet<string>();

            Assembly[] assemblies;
            try { assemblies = AppDomain.CurrentDomain.GetAssemblies(); }
            catch { return hooks; }

            var self = typeof(BuildCommand).Assembly;
            foreach (var asm in assemblies)
            {
                if (asm == null) continue;
                string asmName = asm.GetName().Name ?? string.Empty;

                if (asmName.StartsWith("Unity", StringComparison.Ordinal)
                    || asmName.StartsWith("System", StringComparison.Ordinal)
                    || asmName.StartsWith("Mono", StringComparison.Ordinal)
                    || asmName.StartsWith("netstandard", StringComparison.Ordinal)
                    || asmName == "mscorlib")
                    continue;

                if (asm != self && asmName.IndexOf("Editor", StringComparison.OrdinalIgnoreCase) < 0)
                    continue;

                Type[] types;
                try { types = asm.GetTypes(); }
                catch (ReflectionTypeLoadException e) { types = e.Types; }
                catch { continue; }
                if (types == null) continue;

                foreach (var t in types)
                {
                    if (t == null || !t.IsClass || t.IsAbstract || t.IsInterface || t.IsGenericTypeDefinition)
                        continue;
                    if (!typeof(IBuildProgress).IsAssignableFrom(t))
                        continue;
                    if (t.GetConstructor(Type.EmptyTypes) == null)
                        continue;

                    string key = t.FullName ?? t.AssemblyQualifiedName ?? t.Name;
                    if (!seen.Add(key)) continue;

                    try { hooks.Add((IBuildProgress)Activator.CreateInstance(t)); }
                    catch (Exception e) { Debug.LogWarning("[TBuildTool] 实例化 IBuildProgress 实现 " + key + " 失败: " + e.Message); }
                }
            }
            return hooks;
        }

        private static void InvokeBuildProgress(List<IBuildProgress> hooks, BuildProgressContext context,
            Action<IBuildProgress> action, string phaseName)
        {
            if (hooks == null) return;
            foreach (var hook in hooks)
            {
                try { action(hook); }
                catch (Exception e)
                {
                    Debug.LogWarning("[TBuildTool] IBuildProgress." + phaseName + " 钩子异常（" + hook.GetType().FullName + "）: " + e.Message);
                }
            }
        }

        // ─────────────────────────── 签名 / 参数 ───────────────────────────

        private static void ApplyAndroidSigning(BuildTarget target, string keystoreName, string keystoreAlias,
            string keystorePass, string keyaliasPass)
        {
            if (target != BuildTarget.Android)
                return;

            if (!string.IsNullOrEmpty(keystoreName))
            {
                PlayerSettings.Android.useCustomKeystore = true;
                PlayerSettings.Android.keystoreName = StripInproject(keystoreName);
                Debug.Log($"[TBuildTool] keystore 文件 → {PlayerSettings.Android.keystoreName}");
            }

            if (!string.IsNullOrEmpty(keystoreAlias))
            {
                PlayerSettings.Android.keyaliasName = keystoreAlias;
                Debug.Log($"[TBuildTool] key alias → {keystoreAlias}");
            }

            if (string.IsNullOrEmpty(keyaliasPass))
                keyaliasPass = keystorePass;

            if (!string.IsNullOrEmpty(keystorePass))
            {
                PlayerSettings.Android.keystorePass = keystorePass;
                PlayerSettings.Android.keyaliasPass = keyaliasPass;
                Debug.Log("[TBuildTool] 已注入 keystore / key 密码（不打印明文）");
            }
        }

        private static string StripInproject(string p)
        {
            return p.StartsWith("{inproject}:") ? p.Substring("{inproject}:".Length).Trim() : p;
        }

        /// <summary>
        /// 安卓构建目标类型：apk（默认） / aab（Google Play 分包） / gradleProject（导出 Android Studio 工程）。
        /// 通过 EditorUserBuildSettings 全局开关控制（Unity 6000.3 Build Profile 构建同样生效，
        /// 已用真实编辑器探针验证 buildAppBundle / exportAsGoogleAndroidProject 均存在）。
        /// </summary>
        private static void ApplyAndroidBuildKind(BuildTarget target, string kind)
        {
            if (target != BuildTarget.Android)
                return;

            if (string.IsNullOrEmpty(kind))
            {
                Debug.Log("[TBuildTool] 安卓构建目标未指定，默认 APK (.apk)");
                return;
            }

            switch (kind.Trim().ToLowerInvariant())
            {
                case "aab":
                    EditorUserBuildSettings.buildAppBundle = true;
                    EditorUserBuildSettings.exportAsGoogleAndroidProject = false;
                    Debug.Log("[TBuildTool] 安卓构建目标 → AAB (.aab)");
                    break;
                case "gradleproject":
                case "gradle":
                case "asproject":
                case "androidstudio":
                    EditorUserBuildSettings.buildAppBundle = false;
                    EditorUserBuildSettings.exportAsGoogleAndroidProject = true;
                    Debug.Log("[TBuildTool] 安卓构建目标 → 导出 Android Studio 工程（Gradle 工程目录）");
                    break;
                default:
                    EditorUserBuildSettings.buildAppBundle = false;
                    EditorUserBuildSettings.exportAsGoogleAndroidProject = false;
                    Debug.Log("[TBuildTool] 安卓构建目标 → APK (.apk)（未知类型 " + kind + "，按默认 APK 处理）");
                    break;
            }
        }

        private static string GetArg(string[] args, string name)
        {
            for (int i = 0; i < args.Length - 1; i++)
                if (args[i] == name)
                    return args[i + 1];
            return null;
        }
    }
}

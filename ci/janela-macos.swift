// Só no runner que acabou de instalar o PKG. Nenhum pixel é lido.
import AppKit
import CoreGraphics

let env = ProcessInfo.processInfo.environment
guard env["RUNNER_ENVIRONMENT"] == "github-hosted" || env["KKVM_VM_DESCARTAVEL"] == "1",
      CommandLine.arguments.count == 2, let owner = pid_t(CommandLine.arguments[1]) else {
    exit(2)
}

func visible() -> Bool {
    guard let windows = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
    ) as? [[String: Any]] else { return false }
    return windows.contains { window in
        guard window[kCGWindowOwnerPID as String] as? pid_t == owner,
              window[kCGWindowLayer as String] as? Int == 0,
              let bounds = window[kCGWindowBounds as String] as? [String: Any],
              let width = bounds["Width"] as? Double,
              let height = bounds["Height"] as? Double else { return false }
        // A janela que só apresenta uma falha de inicialização mede 420 × 200.
        return width >= 500 && height >= 400
    }
}

let start = ProcessInfo.processInfo.systemUptime
while ProcessInfo.processInfo.systemUptime - start < 30 {
    if let app = NSRunningApplication(processIdentifier: owner),
       app.bundleIdentifier == "app.kluser.kvm", app.isFinishedLaunching, visible() {
        // Solicita o encerramento normal à instância exata que o ensaio iniciou.
        exit(app.terminate() ? 0 : 1)
    }
    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
}
exit(1)

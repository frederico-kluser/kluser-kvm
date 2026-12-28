# Só no runner que acabou de instalar o MSI. Não lê conteúdo da tela.
param([Parameter(Mandatory=$true)][int]$Processo)
$ErrorActionPreference = "Stop"
if ($env:RUNNER_ENVIRONMENT -ne "github-hosted" -and $env:KKVM_VM_DESCARTAVEL -ne "1") {
    throw "Use uma máquina descartável"
}
$programa = Get-Process -Id $Processo
if ($programa.ProcessName -ne "kluser-kvm") { throw "Processo inesperado" }
$tempo = [Diagnostics.Stopwatch]::StartNew()
while ($tempo.Elapsed.TotalSeconds -lt 30) {
    $programa.Refresh()
    if ($programa.HasExited) { throw "O painel encerrou antes da verificação" }
    if ($programa.MainWindowHandle -ne [IntPtr]::Zero -and
        $programa.MainWindowTitle -eq "Kluser KVM" -and $programa.Responding) {
        if (-not $programa.CloseMainWindow()) { throw "A janela recusou o fechamento" }
        exit 0
    }
    Start-Sleep -Milliseconds 100
}
throw "A janela principal não apareceu"

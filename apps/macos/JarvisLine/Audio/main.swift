import AVFoundation
import Foundation

// 2: device never started (fallback allowed); 3: playback may have been audible.
final class Completion: NSObject, AVAudioPlayerDelegate {
    var result: Int32?
    func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        result = flag ? 0 : 3
    }
    func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        result = 3
    }
}

func play() throws -> Int32 {
    let validateOnly = Array(CommandLine.arguments.dropFirst()) == ["--validate"]
    guard CommandLine.arguments.count == 1 || validateOnly else { return 2 }
    let limit = 96_000 * 2 * 60 + 4096
    var audio = Data()
    while let bytes = try FileHandle.standardInput.read(upToCount: 65_536), !bytes.isEmpty {
        guard audio.count <= limit - bytes.count else { return 2 }
        audio.append(bytes)
    }
    guard audio.count >= 44, audio.prefix(4) == Data("RIFF".utf8),
          audio[8..<12] == Data("WAVE".utf8) else { return 2 }
    let player = try AVAudioPlayer(data: audio, fileTypeHint: AVFileType.wav.rawValue)
    guard player.numberOfChannels == 1, player.duration > 0, player.duration <= 61 else { return 2 }
    if validateOnly { return 0 }
    let completed = Completion()
    player.delegate = completed
    guard player.prepareToPlay(), player.play() else { return 2 }
    let deadline = ProcessInfo.processInfo.systemUptime + player.duration + 5
    while completed.result == nil && ProcessInfo.processInfo.systemUptime < deadline {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
    }
    player.stop()
    return completed.result ?? 3
}

do { exit(try play()) } catch { exit(2) }

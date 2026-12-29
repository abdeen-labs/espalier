// espalier-askpass: git's way back into Espalier for SSH prompts, HTTPS
// credentials, and hooks, built by the package so tests can run it. See
// Helper.swift in EspalierAskpass.

import EspalierAskpass
import Foundation

exit(Helper.run(arguments: CommandLine.arguments, environment: ProcessInfo.processInfo.environment))

// Compiled in the same module as unmodified WhiteboardCore sources by export-fixtures.py.
import Foundation

@main struct ExportFixtures {
  static func main() throws {
    let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    func write(_ name: String, _ data: Data) throws { try data.write(to: output.appendingPathComponent(name)) }
    let peer = "pkA"
    let color: Int32 = -16754760
    let profile = try UserProfile(peerKey: peer, displayName: "Ada 🎨", colorArgb: color)
    try write("user-profile.json", Data(OperationJSON.encode(profile).utf8))
    var operations: [BoardOperation] = []
    for (index, kind) in ["freehand", "line", "rectangle", "ellipse", "text"].enumerated() {
      let id = OperationId(senderPeerKey: peer, senderSequence: Int64(index + 1))
      let stamp = OperationStamp(lamport: Int64(index + 1), peerKey: peer, senderSequence: id.senderSequence)
      let oid = ObjectId(origin: id)
      let start = LogicalPoint(x: 10, y: 20), end = LogicalPoint(x: 300, y: 400)
      let object: BoardObject
      switch kind {
      case "freehand": object = .freehand(.init(id: oid, stamp: stamp, colorArgb: color, points: [start, end]))
      case "line": object = .line(.init(id: oid, stamp: stamp, colorArgb: color, start: start, end: end))
      case "rectangle": object = .rectangle(.init(id: oid, stamp: stamp, colorArgb: color, start: start, end: end))
      case "ellipse": object = .ellipse(.init(id: oid, stamp: stamp, colorArgb: color, start: start, end: end))
      default: object = .text(.init(id: oid, stamp: stamp, colorArgb: color, anchor: start, text: "café 🎨 / \"\\ ", font: .serif))
      }
      let operation = BoardOperation.commit(.init(id: id, stamp: stamp, boardObject: object, gestureId: "g\(index)"))
      operations.append(operation)
      try write("object-\(kind).json", Data(canonicalJSONString(object).utf8))
      try write("commit-\(kind).json", Data(OperationJSON.encode(operation).utf8))
      try write("operation-\(kind).pb", WhiteboardProtocol.operationEnvelope(operation))
    }
    for n in 6...8 {
      let id = OperationId(senderPeerKey: peer, senderSequence: Int64(n))
      let stamp = OperationStamp(lamport: Int64(n), peerKey: peer, senderSequence: Int64(n))
      let operation: BoardOperation
      let name: String
      switch n {
      case 6: name = "erase"; operation = .erase(.init(id: id, stamp: stamp, path: [.init(x: 50, y: 0), .init(x: 50, y: 500)]))
      case 7: name = "clear"; operation = .clear(.init(id: id, stamp: stamp))
      default: name = "profile"; operation = .profileUpdate(.init(id: id, stamp: stamp, profile: profile))
      }
      operations.append(operation)
      try write("\(name).json", Data(OperationJSON.encode(operation).utf8))
      try write("operation-\(name).pb", WhiteboardProtocol.operationEnvelope(operation))
    }
    let state = BoardReducer.merge(BoardState(), operations: operations)
    let snapshot = try WhiteboardProtocol.snapshotBytes(state)
    try write("snapshot.bin", snapshot)
    try write("digest.bin", WhiteboardProtocol.stateDigest(state))
    try write("hello.pb", WhiteboardProtocol.helloEnvelope(peerKey: peer, sequence: 8, lamport: 8, profile: profile, state: state))
    let preview = LivePreview(peerKey: peer, tool: .pen, colorArgb: color, points: [.init(x: 100, y: 200), .init(x: 95, y: 230)], expiresAtMillis: 2000, gestureId: "g-live")
    try write("live.pb", WhiteboardProtocol.encodeLive(preview, sequence: 9, senderSessionId: "session-A"))
    func control(_ name: String, _ payload: Ditto_Whiteboard_V4_Envelope.OneOf_Payload) throws {
      var e = Ditto_Whiteboard_V4_Envelope()
      e.protocolVersion = 5; e.boardID = boardID; e.senderPeerKey = peer; e.senderSequence = 8; e.lamport = 8; e.payload = payload
      try write(name + ".pb", e.serializedData())
    }
    var begin = Ditto_Whiteboard_V4_SnapshotBegin()
    begin.transferID = "transfer-A"; begin.chunkCount = 1; begin.byteCount = UInt64(snapshot.count); begin.sha256 = WhiteboardProtocol.sha256(snapshot)
    try control("snapshot-begin", .snapshotBegin(begin))
    var chunk = Ditto_Whiteboard_V4_SnapshotChunk()
    chunk.transferID = begin.transferID; chunk.index = 0; chunk.data = snapshot
    try control("snapshot-chunk", .snapshotChunk(chunk))
    var end = Ditto_Whiteboard_V4_SnapshotEnd(); end.transferID = begin.transferID
    try control("snapshot-end", .snapshotEnd(end))
    var ack = Ditto_Whiteboard_V4_SnapshotAck(); ack.transferID = begin.transferID; ack.busy = true; ack.error = "Hydration slot busy"
    try control("snapshot-ack", .snapshotAck(ack))
    var reliable = Ditto_Whiteboard_V4_ReliableChunk()
    let frame = try WhiteboardProtocol.operationEnvelope(operations[0])
    reliable.transferID = "reliable-A"; reliable.chunkCount = 1; reliable.byteCount = UInt64(frame.count); reliable.sha256 = WhiteboardProtocol.sha256(frame); reliable.data = frame
    try control("reliable-chunk", .reliableChunk(reliable))
    let parent = ObjectId(origin: OperationId(senderPeerKey: "a", senderSequence: 1))
    try write("fragment-id.txt", Data(BoardGeometry.childObjectId(parent, eraserOperationId: .init(senderPeerKey: "b", senderSequence: 1), index: 0).fragmentDigest.utf8))
    // Same id, values whose UTF-16 and UTF-8 lexical orders differ.
    if case .commit(var commit) = operations[4], case .text(var text) = commit.boardObject {
      for (name, value) in [("conflict-bmp", "\u{E000}"), ("conflict-astral", "\u{10000}")] {
        text.text = value; commit.boardObject = .text(text)
        try write(name + ".json", Data(OperationJSON.encode(.commit(commit)).utf8))
      }
    }
    let escaped = "a\"b\\c/d\te\rf\u{0C}g\u{08}h\u{01}"
    try write("escaped-string.json", Data(canonicalJSONString(escaped).utf8))
  }
}

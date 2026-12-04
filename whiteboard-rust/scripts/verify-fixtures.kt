package com.ditto.whiteboard.protocol

import com.ditto.whiteboard.domain.*
import com.ditto.whiteboard.protocol.proto.*
import java.io.File

fun main(args: Array<String>) {
    val directory = File(args[0])
    fun bytes(name: String) = File(directory, name).readBytes()
    val operations = WhiteboardProtocol.snapshotOperations(bytes("snapshot.bin"))
    val state = BoardReducer.merge(BoardState(), operations)
    check(WhiteboardProtocol.snapshotBytes(state).contentEquals(bytes("snapshot.bin")))
    check(WhiteboardProtocol.stateDigest(state).contentEquals(bytes("digest.bin")))
    for (name in listOf("freehand", "line", "rectangle", "ellipse", "text", "erase", "clear", "profile")) {
        val envelope = Envelope.parseFrom(bytes("operation-$name.pb"))
        val operation = WhiteboardProtocol.decodeOperation(envelope, "pkA")
        val reencoded = Envelope.parseFrom(WhiteboardProtocol.operationEnvelope(operation))
        check(reencoded == envelope)
        check(reencoded.operation.operationJson == envelope.operation.operationJson)
    }
    val profile = WhiteboardProtocol.decodeProfile(bytes("user-profile.json"), "pkA")
    val hello = Envelope.parseFrom(bytes("hello.pb"))
    val generatedHello = Envelope.parseFrom(WhiteboardProtocol.helloEnvelope("pkA", 8, 8, profile, state))
    check(hello == generatedHello)
    val live = WhiteboardProtocol.decodeLive(bytes("live.pb"), 0, "pkA")
    check(live is ProtocolDecodeResult.Compatible)
    check(LiveEnvelope.parseFrom(WhiteboardProtocol.encodeLive(live.value, 9, "session-A")) == LiveEnvelope.parseFrom(bytes("live.pb")))
    for (name in listOf("snapshot-begin", "snapshot-chunk", "snapshot-end", "snapshot-ack", "reliable-chunk")) {
        val decoded = WhiteboardProtocol.decodeEnvelope(bytes("$name.pb"), "pkA")
        check(decoded is ProtocolDecodeResult.Compatible)
    }
    File(directory, "kotlin-snapshot.bin").writeBytes(WhiteboardProtocol.snapshotBytes(state))
    File(directory, "kotlin-digest.bin").writeBytes(WhiteboardProtocol.stateDigest(state))
    println("Kotlin canonical JSON, protobuf, live, snapshot, and digest fixtures match Swift")
}

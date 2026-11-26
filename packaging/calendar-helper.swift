// calendar-helper — MairiePilot's bridge to the Mac's calendars (EventKit).
//
// The Mac's calendar store holds every account set up in the Calendar app
// (iCloud, Google, Exchange…), so this one bridge reaches all of them.
// Built by packaging/macos.sh and shipped inside MairiePilot.app.
//
// Usage: calendar-helper <command>, input as JSON on stdin where noted,
// output as JSON on stdout. Dates are local time, "yyyy-MM-dd HH:mm".
//   status | request | calendars
//   events <from> <to>
//   create   {calendar?, title, date, start?, end?, location?, notes?, weekly?}
//   update   {id, occurrence?, title?, date?, start?, end?, location?, notes?}
//   delete   {id, occurrence?}
import EventKit
import Foundation

let store = EKEventStore()

func emit(_ value: Any) -> Never {
    let data = try! JSONSerialization.data(withJSONObject: value, options: [])
    FileHandle.standardOutput.write(data)
    exit(0)
}

func fail(_ message: String) -> Never {
    let data = try! JSONSerialization.data(withJSONObject: ["error": message], options: [])
    FileHandle.standardOutput.write(data)
    exit(1)
}

func accessState() -> String {
    let status = EKEventStore.authorizationStatus(for: .event)
    if #available(macOS 14.0, *), status == .fullAccess { return "granted" }
    switch status {
    case .authorized: return "granted"
    case .notDetermined: return "undetermined"
    default: return "denied"
    }
}

func requireAccess() {
    if accessState() != "granted" {
        fail("MairiePilot is not allowed to use your calendars yet. Allow it on the Connections page.")
    }
}

let stamp: DateFormatter = {
    let f = DateFormatter()
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd HH:mm"
    return f
}()

func parse(_ text: String) -> Date? {
    let t = text.trimmingCharacters(in: .whitespaces)
    return stamp.date(from: t.count == 10 ? t + " 00:00" : t)
}

func input() -> [String: Any] {
    let data = FileHandle.standardInput.readDataToEndOfFile()
    guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
        fail("The request was not understood.")
    }
    return object
}

func text(_ object: [String: Any], _ key: String) -> String? {
    (object[key] as? String).flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 }
}

func describe(_ event: EKEvent) -> [String: Any] {
    [
        "id": event.eventIdentifier ?? "",
        "calendar": event.calendar?.title ?? "",
        "title": event.title ?? "",
        "start": stamp.string(from: event.startDate),
        "end": stamp.string(from: event.endDate),
        "allDay": event.isAllDay,
        "location": event.location ?? "",
        "notes": String((event.notes ?? "").prefix(500)),
        "repeats": event.hasRecurrenceRules,
    ]
}

/// Set an event's times from a date and optional start/end clock times.
func schedule(_ event: EKEvent, date: String, start: String?, end: String?) {
    guard let day = parse(date) else { fail("The date must look like 2026-11-16.") }
    if let start = start {
        guard let from = parse("\(date) \(start)") else { fail("The start time must look like 08:30.") }
        var to = end.flatMap { parse("\(date) \($0)") } ?? from.addingTimeInterval(3600)
        if to <= from { to = from.addingTimeInterval(3600) }
        event.isAllDay = false
        event.startDate = from
        event.endDate = to
    } else {
        event.isAllDay = true
        event.startDate = day
        event.endDate = day
    }
}

/// One occurrence of an event: the one starting at `occurrence` if given
/// (repeating events share an identifier), otherwise the event itself.
func find(_ request: [String: Any]) -> EKEvent {
    guard let id = text(request, "id") else { fail("An event id is required.") }
    if let when = text(request, "occurrence").flatMap(parse) {
        let dayStart = Calendar.current.startOfDay(for: when)
        let predicate = store.predicateForEvents(withStart: dayStart, end: dayStart.addingTimeInterval(86400), calendars: nil)
        if let match = store.events(matching: predicate).first(where: { $0.eventIdentifier == id }) { return match }
    }
    guard let event = store.event(withIdentifier: id) else { fail("That event no longer exists.") }
    return event
}

let arguments = CommandLine.arguments
guard arguments.count >= 2 else { fail("No command given.") }

switch arguments[1] {
case "status":
    emit(["access": accessState()])

case "request":
    let done = DispatchSemaphore(value: 0)
    if #available(macOS 14.0, *) {
        store.requestFullAccessToEvents { _, _ in done.signal() }
    } else {
        store.requestAccess(to: .event) { _, _ in done.signal() }
    }
    done.wait()
    emit(["access": accessState()])

case "calendars":
    requireAccess()
    let fallback = store.defaultCalendarForNewEvents?.calendarIdentifier
    emit(store.calendars(for: .event).map { ["name": $0.title, "writable": $0.allowsContentModifications, "default": $0.calendarIdentifier == fallback] })

case "events":
    requireAccess()
    guard arguments.count >= 4, let from = parse(arguments[2]), let to = parse(arguments[3]) else { fail("A start and end date are required.") }
    // Repeating events are expanded into their individual occurrences.
    let found = store.events(matching: store.predicateForEvents(withStart: from, end: to, calendars: nil))
    emit(found.sorted { $0.startDate < $1.startDate }.prefix(200).map(describe))

case "create":
    requireAccess()
    let request = input()
    guard let title = text(request, "title"), let date = text(request, "date") else { fail("A title and a date are required.") }
    let event = EKEvent(eventStore: store)
    let writable = store.calendars(for: .event).filter { $0.allowsContentModifications }
    if let wanted = text(request, "calendar") {
        guard let calendar = writable.first(where: { $0.title.caseInsensitiveCompare(wanted) == .orderedSame }) else {
            fail("There is no calendar named \"\(wanted)\" that can be changed. Available: \(writable.map { $0.title }.joined(separator: ", ")).")
        }
        event.calendar = calendar
    } else {
        guard let calendar = store.defaultCalendarForNewEvents ?? writable.first else { fail("No calendar on this Mac accepts new events.") }
        event.calendar = calendar
    }
    event.title = title
    schedule(event, date: date, start: text(request, "start"), end: text(request, "end"))
    event.location = text(request, "location")
    event.notes = text(request, "notes")
    if request["weekly"] as? Bool == true {
        event.addRecurrenceRule(EKRecurrenceRule(recurrenceWith: .weekly, interval: 1, end: nil))
    }
    do { try store.save(event, span: .thisEvent, commit: true) } catch { fail("The event could not be saved: \(error.localizedDescription)") }
    emit(describe(event))

case "update":
    requireAccess()
    let request = input()
    let event = find(request)
    if let title = text(request, "title") { event.title = title }
    if let location = request["location"] as? String { event.location = location }
    if let notes = request["notes"] as? String { event.notes = notes }
    if text(request, "date") != nil || text(request, "start") != nil || text(request, "end") != nil {
        let current = stamp.string(from: event.startDate)
        let date = text(request, "date") ?? String(current.prefix(10))
        let start = text(request, "start") ?? (event.isAllDay ? nil : String(current.suffix(5)))
        // Keep the event's length when only the start moves.
        let length = event.endDate.timeIntervalSince(event.startDate)
        schedule(event, date: date, start: start, end: text(request, "end"))
        if text(request, "end") == nil, start != nil, length > 0 { event.endDate = event.startDate.addingTimeInterval(length) }
    }
    do { try store.save(event, span: .thisEvent, commit: true) } catch { fail("The event could not be changed: \(error.localizedDescription)") }
    emit(describe(event))

case "delete":
    requireAccess()
    let event = find(input())
    let summary = describe(event)
    do { try store.remove(event, span: .thisEvent, commit: true) } catch { fail("The event could not be deleted: \(error.localizedDescription)") }
    emit(["deleted": true, "event": summary])

default:
    fail("Unknown command \(arguments[1]).")
}

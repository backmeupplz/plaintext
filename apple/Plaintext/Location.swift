import Combine
import CoreLocation
import MapKit
import SwiftUI

/// Where this device is, asked once each time `find` is called and at no other time; `stop` forgets it (DESIGN "Locations
/// and Nearby"). The first `find` brings up the system's permission.
@MainActor
final class Locator: NSObject, ObservableObject, CLLocationManagerDelegate {
    enum State: Equatable {
        case off, finding, denied, failed
        case found(lat: Double, lon: Double, accuracy: Double)
    }

    let objectWillChange = ObservableObjectPublisher()
    @Tracked private(set) var state = State.off
    private var manager: CLLocationManager?
    private var then: ((State) -> Void)?

    func find(_ then: ((State) -> Void)? = nil) {
        stop()
        self.then = then
        state = .finding
        #if DEBUG
        // The UI tests' and screenshots' position ("lat,lon", or "denied"), since a test can't answer a Mac's prompt.
        if let at = ProcessInfo.processInfo.environment["PT_LOCATION"] {
            let n = at.split(separator: ",").compactMap { Double($0) }
            return done(n.count == 2 ? .found(lat: n[0], lon: n[1], accuracy: 10) : .denied)
        }
        #endif
        let m = CLLocationManager()
        manager = m
        m.desiredAccuracy = kCLLocationAccuracyNearestTenMeters
        // Its answer about the permission comes right after, changed or not.
        m.delegate = self
    }

    func stop() {
        manager?.delegate = nil
        manager?.stopUpdatingLocation()
        (manager, then, state) = (nil, nil, .off)
    }

    private func done(_ s: State) {
        let then = then
        stop()
        state = s
        then?(s)
    }

    nonisolated func locationManagerDidChangeAuthorization(_ m: CLLocationManager) {
        MainActor.assumeIsolated {
            guard state == .finding else { return }
            switch m.authorizationStatus {
            case .notDetermined: m.requestWhenInUseAuthorization()
            case .denied, .restricted: done(.denied)
            default: m.requestLocation()
            }
        }
    }

    nonisolated func locationManager(_: CLLocationManager, didUpdateLocations found: [CLLocation]) {
        MainActor.assumeIsolated {
            guard let l = found.last, l.horizontalAccuracy >= 0 else { return }
            done(.found(lat: l.coordinate.latitude, lon: l.coordinate.longitude, accuracy: l.horizontalAccuracy))
        }
    }

    nonisolated func locationManager(_: CLLocationManager, didFailWithError error: Error) {
        MainActor.assumeIsolated { done((error as? CLError)?.code == .denied ? .denied : .failed) }
    }

    /// The system's own settings for this permission.
    static func openSettings() {
        #if os(macOS)
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices")!)
        #else
        UIApplication.shared.open(URL(string: UIApplication.openSettingsURLString)!)
        #endif
    }
}

/// Meters as people say them where they are: "120 m", "0.8 mi".
func distanceText(_ meters: Double) -> String {
    Measurement(value: meters, unit: UnitLength.meters).formatted(.measurement(width: .abbreviated, usage: .road))
}

/// What Nearby says when it has no items to list: that it's looking, why it can't, or that nothing is near.
struct NearbyEmpty: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject var locator: Locator

    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "location").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
            switch locator.state {
            case .off, .finding:
                Working(text: t("Finding where you are…"))
            case .denied:
                said(t("Plaintext can’t see where you are"), t("Allow location for Plaintext in this device’s settings, then try again. Nearby uses it only while it’s open, and Plaintext sends it nowhere."))
                Button("Open Settings") { Locator.openSettings() }.buttonStyle(.borderedProminent)
                Button("Try again") { model.findNearby() }
            case .failed:
                said(t("Couldn’t find where you are"), t("Check that location is turned on for this device, then try again."))
                Button("Try again") { model.findNearby() }.buttonStyle(.borderedProminent)
            case .found:
                said(t("Nothing nearby"), t("Items with a location within a kilometer of you show here."))
                Button("Look again") { model.findNearby() }
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Palette.bg)
    }

    @ViewBuilder private func said(_ title: String, _ text: String) -> some View {
        Text(title).font(.title3.weight(.semibold)).multilineTextAlignment(.center)
        Text(text).multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 320)
    }
}

/// Under Nearby's list: how rough the position is, when that's why something farther away is listed, and a way to look
/// again after moving.
struct NearbyNote: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject var locator: Locator

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if case .found(_, _, let accuracy) = locator.state, accuracy > 1000 {
                Text(t("This device knows where you are only to within {distance}, so some of these may be farther away.", ["distance": distanceText(accuracy)]))
            }
            Button("Look again") { model.findNearby() }.font(.footnote).buttonStyle(.borderless).disabled(locator.state == .finding)
        }
    }
}

/// Under a location's field in the editor: put this device's position there, pick a place on a map, and what Nearby needs.
struct LocationTools: View {
    @Binding var value: String
    @StateObject private var locator = Locator()
    @State private var picking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button {
                locator.find { if case .found(let lat, let lon, _) = $0 { value = locationMoved(value: value, lat: lat, lon: lon) } }
            } label: { Label(locator.state == .finding ? t("Finding where you are…") : t("Use my current location"), systemImage: "location") }
                .disabled(locator.state == .finding)
            Button { picking = true } label: { Label("Pick on a map…", systemImage: "map") }
            switch locator.state {
            case .denied:
                Text("Plaintext can’t see where you are. Allow location for Plaintext in this device’s settings, then try again.").font(.footnote).foregroundStyle(Palette.warn)
                Button("Open Settings") { Locator.openSettings() }
            case .failed:
                Text("Couldn’t find where you are. Check that location is turned on for this device, then try again.").font(.footnote).foregroundStyle(Palette.warn)
            default:
                if !value.isEmpty {
                    Text(locationParts(value: value).lat == nil
                        ? t("An address alone doesn’t show in Nearby. Use your current location, or paste coordinates or a link from a maps app.")
                        : t("Nearby shows this item when you’re within a kilometer of here.")).font(.footnote).foregroundStyle(Palette.muted)
                }
            }
        }
        .buttonStyle(.borderless)
        .onDisappear { locator.stop() }
        .sheet(isPresented: $picking) {
            PlacePicker(value: $value)
                #if os(macOS)
                .frame(width: 560, height: 560)
                #endif
        }
    }
}

/// *Pick on a map…*: Apple's map under a pin that stays in the middle, and a search. Nothing is asked of Apple before
/// *Show the map*, which says what it sees.
private struct PlacePicker: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var value: String
    @State private var asked = false
    @State private var query = ""
    @State private var searching = false
    @State private var missed = false
    @State private var region = MKCoordinateRegion(.world)
    /// An address found by the search, kept with its place until the map is moved off it.
    @State private var found: (name: String, at: CLLocationCoordinate2D)?

    var body: some View {
        NavigationStack {
            Group {
                if asked { map } else { ask }
            }
            .background(Palette.bg)
            .navigationTitle("Pick a place")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                if asked {
                    ToolbarItem(placement: .confirmationAction) { Button("Use this place") { use() }.disabled(region.span.latitudeDelta > 1) }
                }
            }
        }
    }

    private var ask: some View {
        VStack(spacing: 14) {
            Image(systemName: "map").font(.system(size: 40, weight: .light)).foregroundStyle(Palette.accent)
            Text("Apple draws this map, so it sees which area you look at and what you search for.").multilineTextAlignment(.center).frame(maxWidth: 320)
            Text("It learns nothing else about the item.").multilineTextAlignment(.center).foregroundStyle(Palette.muted).frame(maxWidth: 320)
            Button("Show the map") {
                let p = locationParts(value: value)
                query = p.address
                if let lat = p.lat, let lon = p.lon { region = near(CLLocationCoordinate2D(latitude: lat, longitude: lon)) }
                asked = true
            }
            .buttonStyle(.borderedProminent)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var map: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("Search for an address", text: $query).textFieldStyle(.roundedBorder).onSubmit(search)
                Button(action: search) { Image(systemName: "magnifyingglass") }.accessibilityLabel(t("Search")).disabled(searching || query.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            .padding(12)
            if missed { Text("No place found for that address.").font(.footnote).foregroundStyle(Palette.warn).padding(.bottom, 8) }
            Map(coordinateRegion: $region)
                .overlay {
                    // Its point is the middle of the map.
                    Image(systemName: "mappin").font(.system(size: 36)).foregroundStyle(Palette.danger).offset(y: -18).allowsHitTesting(false).accessibilityHidden(true)
                }
            Text("Move the map until the pin is on the place.").font(.footnote).foregroundStyle(Palette.muted).padding(10)
        }
    }

    private func near(_ at: CLLocationCoordinate2D) -> MKCoordinateRegion { MKCoordinateRegion(center: at, latitudinalMeters: 600, longitudinalMeters: 600) }

    private func search() {
        let q = query.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty, !searching else { return }
        (searching, missed) = (true, false)
        let r = MKLocalSearch.Request()
        r.naturalLanguageQuery = q
        MKLocalSearch(request: r).start { answer, _ in
            searching = false
            guard let p = answer?.mapItems.first?.placemark else { missed = true; return }
            found = (q, p.coordinate)
            region = near(p.coordinate)
        }
    }

    private func use() {
        let at = region.center
        // The address searched for, unless the pin was moved well off it (100 m); else what was typed before.
        let named = found.flatMap { f in CLLocation(latitude: at.latitude, longitude: at.longitude).distance(from: CLLocation(latitude: f.at.latitude, longitude: f.at.longitude)) < 100 ? f.name : nil }
        value = locationMoved(value: named ?? locationParts(value: value).address, lat: at.latitude, lon: at.longitude)
        dismiss()
    }
}

import WebKit

@MainActor
enum DashboardData {
    private static let webKitStarted: Void = { _ = WKWebsiteDataStore.nonPersistent() }()

    static func store(for origin: DashboardOrigin) -> WKWebsiteDataStore {
        WKWebsiteDataStore(forIdentifier: origin.dataID)
    }

    static func keepOnly(_ origin: DashboardOrigin?) async {
        webKitStarted
        for id in await WKWebsiteDataStore.allDataStoreIdentifiers where id != origin?.dataID {
            do {
                try await WKWebsiteDataStore.remove(forIdentifier: id)
            } catch {
                await WKWebsiteDataStore(forIdentifier: id)
                    .removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast)
            }
        }
    }
}

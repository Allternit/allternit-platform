import SwiftUI

/// What the company pays for, on a calendar.
struct CompanyRenewalsView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var ahead = 0
    @State private var day: Int?
    @State private var isAdding = false
    @ReducedMotion private var reduceMotion

    private struct Due: Identifiable {
        let renewal: CompanyRenewal, day: Int
        var id: String { renewal.id }
    }

    /// Gregorian, as the record's days and months are.
    private var calendar: Calendar { Calendar(identifier: .gregorian) }
    private var month: Date {
        let start = calendar.dateInterval(of: .month, for: Date())?.start ?? Date()
        return calendar.date(byAdding: .month, value: ahead, to: start) ?? start
    }

    var body: some View {
        let month = month
        let days = calendar.range(of: .day, in: .month, for: month)?.count ?? 30
        let due = store.renewals.compactMap { r in
            r.day(inMonth: calendar.component(.month, from: month), days: days, ahead: ahead).map { Due(renewal: r, day: $0) }
        }.sorted { ($0.day, $0.renewal.name) < ($1.day, $1.renewal.name) }
        let today = ahead == 0 ? calendar.component(.day, from: Date()) : 0
        let shown = due.filter { day == nil ? $0.day >= today : $0.day == day }
        let name = month.formatted(.dateTime.month(.wide))
        List {
            Section {
                VStack(alignment: .leading, spacing: 14) {
                    total(due, today: today, name: name)
                    grid(due, days: days, today: today, month: month, name: name)
                }
                .padding(.vertical, 6)
                .companyRow()
            }
            Section(day.map { "\(name) \($0)" } ?? "Coming up") {
                ForEach(shown) { row($0, month: month) }
                    .onDelete { offsets in offsets.map { shown[$0].id }.forEach(store.removeRenewal) }
                if store.renewals.isEmpty {
                    CompanyEmpty(art: .calendar, title: "Nothing here yet", message: "Add what you pay for and see it on the days it is due.",
                                 actionTitle: "Add a renewal", action: { isAdding = true })
                } else if shown.isEmpty { CompanyNote("Nothing else renews in \(name).").companyRow() }
                if day != nil { Button("Show all") { day = nil }.companyRow() }
            }
            let passed = due.filter { $0.day < today }
            if day == nil, !passed.isEmpty {
                Section("Earlier this month") {
                    ForEach(passed) { row($0, month: month, passed: true) }
                        .onDelete { offsets in offsets.map { passed[$0].id }.forEach(store.removeRenewal) }
                }
            }
            Section { CompanyNote("Add what you pay for, and it shows here on its day every month. Swipe one to remove it.").listRowBackground(Color.clear) }
        }
        .companyList("Renewals")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { isAdding = true } label: { Image(systemName: "plus") }.accessibilityLabel("Add a renewal")
            }
        }
        .sheet(isPresented: $isAdding) { CompanyAddRenewal(month: month) }
    }

    private func total(_ due: [Due], today: Int, name: String) -> some View {
        let left = due.filter { $0.day >= today }.reduce(0) { $0 + $1.renewal.price }
        let before = due.filter { $0.day < today }.reduce(0) { $0 + $1.renewal.price }
        return VStack(alignment: .leading, spacing: 2) {
            Text(CompanyRenewal.money(left)).font(.title.weight(.semibold)).monospacedDigit().foregroundStyle(Color("TextPrimary"))
            CompanyNote(ahead == 0 ? "Left this month, \(CompanyRenewal.money(before)) before today" : "Due in \(name)")
        }
        .accessibilityElement(children: .combine)
    }

    private func grid(_ due: [Due], days: Int, today: Int, month: Date, name: String) -> some View {
        // Monday first, as on the web.
        let blank = (calendar.component(.weekday, from: month) + 5) % 7
        let byDay = Dictionary(grouping: due, by: \.day)
        return VStack(spacing: 6) {
            HStack {
                Text(month.formatted(.dateTime.month(.wide).year())).font(.headline).foregroundStyle(Color("TextPrimary"))
                Spacer()
                step("chevron.left", "Previous month", by: -1).disabled(ahead == 0)
                step("chevron.right", "Next month", by: 1).disabled(ahead >= 11)
            }
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: 7), spacing: 2) {
                ForEach(["M", "T", "W", "T", "F", "S", "S"].indices, id: \.self) { index in
                    Text(["M", "T", "W", "T", "F", "S", "S"][index]).font(.caption2).foregroundStyle(Color("TextTertiary")).accessibilityHidden(true)
                }
                ForEach(0..<(blank + days), id: \.self) { index in
                    if index < blank { Color.clear.frame(height: 44).accessibilityHidden(true) } else { cell(index - blank + 1, byDay[index - blank + 1] ?? [], today: today, name: name) }
                }
            }
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: ahead)
    }

    private func step(_ icon: String, _ label: String, by: Int) -> some View {
        Button {
            Haptics.selection()
            ahead += by
            day = nil
        } label: { Image(systemName: icon).frame(width: 44, height: 44).contentShape(Rectangle()) }
            .buttonStyle(.borderless)
            .accessibilityLabel(label)
    }

    @ViewBuilder private func cell(_ number: Int, _ on: [Due], today: Int, name: String) -> some View {
        let face = VStack(spacing: 3) {
            Text("\(number)").font(.footnote.weight(number == today ? .bold : .regular)).monospacedDigit()
                .foregroundStyle(on.isEmpty && number != today ? Color("TextSecondary") : Color("TextPrimary"))
            Circle().fill(on.isEmpty ? Color.clear : Color("TextPrimary").opacity(number < today ? 0.35 : 1)).frame(width: 6, height: 6)
        }
        .frame(maxWidth: .infinity, minHeight: 44)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(day == number ? Color("FillNeutral") : .clear))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(number == today ? Color("BorderStrong") : .clear, lineWidth: 1))
        .contentShape(Rectangle())
        if on.isEmpty {
            face.accessibilityLabel(number == today ? "Today, \(name) \(number)" : "\(name) \(number)")
        } else {
            Button {
                Haptics.selection()
                day = day == number ? nil : number
            } label: { face }
                .buttonStyle(.plain)
                .accessibilityLabel("\(on.map(\.renewal.name).joined(separator: ", ")), \(name) \(number), \(CompanyRenewal.money(on.reduce(0) { $0 + $1.renewal.price }))")
                .accessibilityAddTraits(day == number ? .isSelected : [])
        }
    }

    private func row(_ due: Due, month: Date, passed: Bool = false) -> some View {
        HStack(spacing: 12) {
            CompanyIcon(name: "creditcard")
            CompanyText(title: due.renewal.name, detail: "\(month.formatted(.dateTime.month(.abbreviated))) \(due.day), \(due.renewal.yearly ? "yearly" : "monthly")\(passed ? ", date passed" : "")")
            Spacer(minLength: 8)
            Text(CompanyRenewal.money(due.renewal.price)).monospacedDigit().foregroundStyle(Color("TextPrimary"))
        }
        .accessibilityElement(children: .combine)
        .companyRow()
    }
}

private struct CompanyAddRenewal: View {
    let month: Date
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var day = Calendar.current.component(.day, from: Date())
    @State private var price: Double?
    @State private var yearly = false

    private var typed: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    TextField("Name", text: $name).companyRow()
                    TextField("Price in dollars", value: $price, format: .number).keyboardType(.decimalPad).companyRow()
                    Picker("Day of the month", selection: $day) { ForEach(1...31, id: \.self) { Text("\($0)").tag($0) } }.companyRow()
                    Toggle("Yearly", isOn: $yearly).companyRow()
                } footer: { if yearly { Text("Every \(month.formatted(.dateTime.month(.wide))).") } }
            }
            .companyList("Add a renewal")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") {
                        store.addRenewal(name: typed, day: day, price: price ?? 0,
                                         yearlyMonth: yearly ? Calendar(identifier: .gregorian).component(.month, from: month) : nil)
                        Haptics.success()
                        dismiss()
                    }
                    .disabled(typed.isEmpty || (price ?? 0) <= 0)
                }
            }
        }
        .presentationDetents([.medium, .large])
    }
}

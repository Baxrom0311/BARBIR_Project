package ai

import "testing"

var catalog = []Candidate{
	{ID: "p1", Name: "Coca-Cola 1.5L", Barcode: "5449000000996"},
	{ID: "p2", Name: "Coca-Cola 0.5L", Barcode: "5449000214911", PackBarcode: "5449000214999"},
	{ID: "p3", Name: "Fanta 1.5L", Barcode: "5449000011527"},
	{ID: "p4", Name: "Olma qizil", Barcode: "2000000000011", IsWeighed: true},
	{ID: "p5", Name: "Non Patir", Barcode: "4780000000011"},
	{ID: "p6", Name: "Pepsi 1L", Barcode: "4060800000019"},
}

func top(t *testing.T, line string) []Match {
	t.Helper()
	return NewIndex(catalog).Match(line)
}

func TestMatchCyrillicVsLatin(t *testing.T) {
	m := top(t, "Кола 1.5л")
	if len(m) == 0 || m[0].ProductID != "p1" {
		t.Fatalf("Кола 1.5л -> %+v", m)
	}
	if m[0].Score < 0.6 {
		t.Errorf("score %.3f", m[0].Score)
	}
	m = top(t, "Кока-Кола 0,5 л")
	if len(m) == 0 || m[0].ProductID != "p2" {
		t.Fatalf("Кока-Кола 0,5 л -> %+v", m)
	}
	if m = top(t, "ФАНТА 1.5 Л"); len(m) == 0 || m[0].ProductID != "p3" {
		t.Fatalf("ФАНТА -> %+v", m)
	}
	if m = top(t, "Пепси 1л"); len(m) == 0 || m[0].ProductID != "p6" {
		t.Fatalf("Пепси -> %+v", m)
	}
}

func TestMatchSizeDiscriminates(t *testing.T) {
	m := top(t, "Cola 0.5 L")
	if len(m) < 2 || m[0].ProductID != "p2" || m[1].ProductID != "p1" || m[0].Score <= m[1].Score {
		t.Fatalf("%+v", m)
	}
}

func TestMatchBarcodeFirst(t *testing.T) {
	m := top(t, "Какой-то товар 5449000214911 x6")
	if len(m) == 0 || m[0].ProductID != "p2" || m[0].Score != 1 {
		t.Fatalf("%+v", m)
	}
	m = top(t, "5449000214999") // pack barcode
	if len(m) == 0 || m[0].ProductID != "p2" || m[0].Score != 1 {
		t.Fatalf("pack barcode: %+v", m)
	}
	m = top(t, "999999999999")
	for _, x := range m {
		if x.Score == 1 {
			t.Fatalf("unknown barcode must not be exact: %+v", m)
		}
	}
}

func TestMatchWeighedAndLimits(t *testing.T) {
	m := top(t, "Олма қизил кг")
	if len(m) == 0 || m[0].ProductID != "p4" || !m[0].IsWeighed {
		t.Fatalf("%+v", m)
	}
	if got := top(t, "Cola"); len(got) > 3 {
		t.Errorf("max 3, got %d", len(got))
	}
	if got := top(t, "zzzz qqqq"); len(got) != 0 {
		t.Errorf("garbage should not match: %+v", got)
	}
	if got := top(t, ""); len(got) != 0 {
		t.Errorf("empty: %+v", got)
	}
	if got := NewIndex(nil).Match("Cola"); len(got) != 0 {
		t.Errorf("empty catalog: %+v", got)
	}
}

func TestMatchDeterministic(t *testing.T) {
	twin := []Candidate{{ID: "b", Name: "Sok"}, {ID: "a", Name: "Sok"}}
	m := NewIndex(twin).Match("Sok")
	if len(m) != 2 || m[0].ProductID != "a" || m[1].ProductID != "b" {
		t.Fatalf("%+v", m)
	}
	for i := 0; i < 20; i++ {
		x := top(t, "кола")
		y := top(t, "кола")
		if len(x) != len(y) {
			t.Fatal("nondeterministic")
		}
		for j := range x {
			if x[j] != y[j] {
				t.Fatal("nondeterministic")
			}
		}
	}
}

func TestMatchExactPair(t *testing.T) {
	m := NewIndex([]Candidate{{ID: "x", Name: "Cola 1.5L"}, {ID: "y", Name: "Cola 0.5L"}}).Match("Кола 1.5л")
	if len(m) == 0 || m[0].ProductID != "x" || m[0].Score != 1 {
		t.Fatalf("%+v", m)
	}
}

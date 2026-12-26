// A stand-in with the photo library's command line and addresses, for the test only.
package main

import ("bytes"; "crypto/sha256"; "flag"; "fmt"; "image"; "image/color"; "image/png"; "io"; "net/http"; "os"; "path/filepath"; "sync")

func main() {
	port := flag.Int("port", 47831, "")
	flag.Bool("no-open", false, "")
	flag.Parse()
	var mu sync.Mutex
	seen, n := map[string]bool{}, 0
	dir := filepath.Join(os.TempDir(), "ka"); os.MkdirAll(dir, 0o755)
	http.HandleFunc("/api/hello", func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, "\"khoanh\"\n") })
	http.HandleFunc("POST /api/library/add", func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("X-KhoAnh") != "1" || r.ParseMultipartForm(32<<20) != nil { w.WriteHeader(400); fmt.Fprint(w, `{"error":"bad"}`); return }
		mu.Lock(); defer mu.Unlock(); n++
		var b []byte; name := ""
		if f, h, e := r.FormFile("file"); e == nil { b, _ = io.ReadAll(f); name = h.Filename }
		c, _, e := image.DecodeConfig(bytes.NewReader(b))
		k := fmt.Sprintf("%x", sha256.Sum256(b))
		os.WriteFile(filepath.Join(dir, fmt.Sprintf("%02d.txt", n)), []byte(fmt.Sprintf("%s file=%s bytes=%d image=%dx%d ok=%v known=%v", r.FormValue("meta"), name, len(b), c.Width, c.Height, e == nil, seen[k])), 0o644)
		fmt.Fprintf(w, `{"file":"a.png","dup":%v}`, seen[k]); seen[k] = true
	})
	http.HandleFunc("/pic.png", func(w http.ResponseWriter, r *http.Request) {
		m := image.NewRGBA(image.Rect(0, 0, 320, 200)); for i := range m.Pix { m.Pix[i] = 255 }
		for y := 0; y < 200; y++ { for x := 0; x < 320; x++ { m.Set(x, y, color.RGBA{255, 0, 255, 255}) } }
		m.Set(0, 0, color.White); w.Header().Set("Content-Type", "image/png"); png.Encode(w, m)
	})
	http.HandleFunc("/pic", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		fmt.Fprint(w, "<title>pic</title><body><a href='http://127.0.0.1:47831/bai?a=1&amp;b=2'><img alt='Hoa sen' src='/pic.png'></a>")
	})
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		fmt.Fprint(w, "<title>Kho Ảnh</title><body style='background:#c2410c;color:#fff;font:40px sans-serif;border:12px solid #0a0'>Stand-in page")
	})
	http.ListenAndServe(fmt.Sprintf("127.0.0.1:%d", *port), nil)
}
